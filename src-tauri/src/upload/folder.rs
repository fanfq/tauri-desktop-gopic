//! 展开本地目录，并在任何子文件上传前为整棵树分配同一个云端根目录。
use super::{cloud, naming};
use crate::models::{FolderRetry, Profile};
use std::{
    collections::HashSet,
    path::{Component, Path},
};

pub(super) enum Input {
    File(String),
    Folder {
        path: String,
        name: String,
        files: Vec<(String, String)>,
    },
    Error(String, String),
}

pub(super) struct Job {
    pub path: String,
    pub target: Result<Option<String>, String>,
}

pub(super) async fn scan(paths: Vec<String>) -> Result<Vec<Input>, String> {
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .filter_map(|path| match scan_input(Path::new(&path)) {
                Ok(Some((name, files))) if !files.is_empty() => {
                    Some(Input::Folder { path, name, files })
                }
                Ok(Some(_)) => None, // 不创建空目录的占位对象。
                Ok(None) => Some(Input::File(path)),
                Err(error) => Some(Input::Error(path, error)),
            })
            .collect()
    })
    .await
    .map_err(|_| "目录扫描任务异常结束".into())
}

type FolderFiles = Vec<(String, String)>;

fn scan_input(path: &Path) -> Result<Option<(String, FolderFiles)>, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| "无法读取待上传路径")?;
    if meta.is_symlink() && std::fs::metadata(path).is_ok_and(|target| target.is_dir()) {
        return Err("请选择实际目录，目录符号链接不能上传".into());
    }
    if !meta.is_dir() {
        return Ok(None);
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("所选目录需要有有效的 UTF-8 名称")?;
    let mut directories = vec![path.to_path_buf()];
    let mut files = Vec::new();
    while let Some(directory) = directories.pop() {
        let entries = std::fs::read_dir(directory).map_err(|_| "无法读取目录内容")?;
        for entry in entries {
            let entry = entry.map_err(|_| "无法读取目录项")?;
            let kind = entry.file_type().map_err(|_| "无法读取目录项类型")?;
            let child = entry.path();
            // file_type 不跟随符号链接，避免循环和读取目录之外的数据。
            if kind.is_dir() {
                directories.push(child);
            } else if kind.is_file() {
                let relative = key_path(&child, path)?;
                files.push((
                    child
                        .into_os_string()
                        .into_string()
                        .map_err(|_| "路径编码无效")?,
                    relative,
                ));
            }
        }
    }
    files.sort_unstable_by(|left, right| left.1.cmp(&right.1));
    Ok(Some((name.to_string(), files)))
}

fn key_path(path: &Path, root: &Path) -> Result<String, String> {
    path.strip_prefix(root)
        .map_err(|_| "文件不在所选目录内")?
        .components()
        .map(|component| match component {
            Component::Normal(segment) => segment.to_str().ok_or("目录项名称不是有效 UTF-8"),
            _ => Err("目录项路径无效"),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|segments| segments.join("/"))
        .map_err(str::to_owned)
}

pub(super) async fn allocate(inputs: Vec<Input>, profile: &Profile) -> Vec<Job> {
    let mut roots = HashSet::new();
    let mut jobs = Vec::new();
    for input in inputs {
        match input {
            Input::File(path) => jobs.push(Job {
                path,
                target: Ok(None),
            }),
            Input::Error(path, error) => jobs.push(Job {
                path,
                target: Err(error),
            }),
            Input::Folder { path, name, files } => {
                match allocate_root(profile, &name, &mut roots).await {
                    Ok(key) => jobs.extend(files.into_iter().map(|(path, relative)| Job {
                        path,
                        target: Ok(Some(format!("{key}/{relative}"))),
                    })),
                    Err(error) => jobs.push(Job {
                        path,
                        target: Err(error),
                    }),
                }
            }
        }
    }
    jobs
}

async fn allocate_root(
    profile: &Profile,
    name: &str,
    roots: &mut HashSet<String>,
) -> Result<String, String> {
    super::validate_folder_provider(profile)?;
    for number in 0u64.. {
        let name = if number == 0 {
            name.to_string()
        } else {
            format!("{name}({number})")
        };
        let key = naming::object_key(&profile.prefix, &name)?;
        if !roots.contains(&key) && !occupied(profile, &key).await? {
            roots.insert(key.clone());
            return Ok(key);
        }
    }
    unreachable!("folder suffix exhausted")
}

async fn occupied(profile: &Profile, key: &str) -> Result<bool, String> {
    let folder = format!("{key}/");
    let mut cursor = None;
    let mut seen = HashSet::new();
    loop {
        // 查询根名并精确匹配，避免把“旅行照片备份”误认为“旅行照片”已占用。
        let page = cloud::list(profile, key, cursor.as_deref(), false)
            .await
            .map_err(|error| format!("无法检查云端目录是否重名：{error}"))?;
        if page.folders.contains(&folder)
            || page
                .files
                .iter()
                .any(|object| object.key == key || object.key.starts_with(&folder))
        {
            return Ok(true);
        }
        let Some(next) = page.next else {
            return Ok(false);
        };
        if !seen.insert(next.clone()) {
            return Err("云端目录列表重复返回相同分页标记".into());
        }
        cursor = Some(next);
    }
}

pub(super) fn destination(profile: &Profile) -> String {
    // 借用云端缓存的桶隔离规则，加上上传配置的前缀以识别重试目标。
    format!(
        "{}{}",
        cloud::metadata_prefix(profile),
        profile.prefix.trim().trim_matches('/')
    )
}

pub(super) fn retry_key(
    profile: &Profile,
    path: &str,
    retry: &FolderRetry,
) -> Result<String, String> {
    if retry.destination != destination(profile) {
        return Err("上传目标已变更，请重新选择文件夹".into());
    }
    let prefix = naming::object_key(&profile.prefix, "")?;
    let relative = retry
        .object_key
        .strip_prefix(&prefix)
        .ok_or("重试路径无效")?;
    if !relative.contains('/')
        || relative
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
        || relative.rsplit('/').next() != Path::new(path).file_name().and_then(|part| part.to_str())
    {
        return Err("重试路径无效".into());
    }
    Ok(retry.object_key.clone())
}
