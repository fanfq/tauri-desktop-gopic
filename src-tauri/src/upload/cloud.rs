//! 云端浏览使用独立元数据请求，只有封面和原图命令允许读取对象内容。
use super::{checked, naming, network_error, response_text, signing, thumbnail};
use crate::{models::Profile, store::Store};
use base64::{Engine, engine::general_purpose::URL_SAFE};
use hmac::{Hmac, Mac};
use reqwest::{Client, Method, Response, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    time::Duration,
};
use url::Url;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Object {
    pub key: String,
    pub bytes: u64,
    pub version: String,
    pub modified: String,
    pub url: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page {
    pub files: Vec<Object>,
    pub folders: Vec<String>,
    pub next: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct S3Page {
    #[serde(rename = "Contents", default)]
    files: Vec<S3Object>,
    #[serde(rename = "CommonPrefixes", default)]
    folders: Vec<S3Prefix>,
    next_continuation_token: Option<String>,
    encoding_type: Option<String>,
    #[serde(default)]
    is_truncated: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct S3Object {
    key: String,
    size: u64,
    #[serde(rename = "ETag", default)]
    etag: String,
    #[serde(default)]
    last_modified: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct S3Prefix {
    prefix: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KodoPage {
    #[serde(default)]
    items: Vec<KodoObject>,
    #[serde(default)]
    common_prefixes: Vec<String>,
    marker: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KodoObject {
    key: String,
    fsize: u64,
    hash: String,
    put_time: i64,
}

fn client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(network_error)
}

fn s3_request(
    client: &Client,
    profile: &Profile,
    method: Method,
    url: Url,
) -> Result<reqwest::RequestBuilder, String> {
    let time = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let headers = signing::s3_headers(profile, method.as_str(), &url, 0, "", &time)?;
    Ok(client.request(method, url).headers(headers))
}

fn kodo_signature(profile: &Profile, data: &str) -> String {
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(profile.secret.trim().as_bytes())
        .expect("HMAC accepts any key");
    mac.update(data.as_bytes());
    format!(
        "{}:{}",
        profile.access.trim(),
        URL_SAFE.encode(mac.finalize().into_bytes())
    )
}

fn kodo_private_url(profile: &Profile, mut url: Url) -> Url {
    url.query_pairs_mut()
        .append_pair("e", &(chrono::Utc::now().timestamp() + 600).to_string());
    let signature = kodo_signature(profile, url.as_str());
    url.query_pairs_mut().append_pair("token", &signature);
    url
}

fn kodo_request(
    client: &Client,
    profile: &Profile,
    method: Method,
    url: Url,
) -> Result<reqwest::RequestBuilder, String> {
    let host = url.host_str().ok_or("七牛 API 地址无效")?;
    let query = url
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let content_type = "application/x-www-form-urlencoded";
    let payload = format!(
        "{method} {}{query}\nHost: {host}\nContent-Type: {content_type}\n\n",
        url.path()
    );
    Ok(client
        .request(method, url)
        .header(header::CONTENT_TYPE, content_type)
        .header(
            header::AUTHORIZATION,
            format!("Qiniu {}", kodo_signature(profile, &payload)),
        ))
}

fn object_url(profile: &Profile, key: &str) -> Result<String, String> {
    // URL 的点段会被网络栈规范化，拒绝读取或删除可能指向其他对象的键。
    if key.is_empty() || key.split('/').any(|segment| matches!(segment, "." | "..")) {
        return Err("对象键不支持安全访问".into());
    }
    let fallback = if profile.provider == "qiniu" {
        None
    } else {
        Some(naming::object_url(profile, key)?)
    };
    naming::public_url(profile, key, fallback.as_ref())
}

fn decode_key(value: String, encoded: bool) -> String {
    if !encoded {
        return value;
    }
    // ListObjectsV2 的 URL 编码不是表单编码，字面加号不能变成空格。
    let safe = value.replace('+', "%2B");
    url::form_urlencoded::parse(safe.as_bytes())
        .next()
        .map(|(key, _)| key.into_owned())
        .unwrap_or_default()
}

pub(crate) async fn list(
    profile: &Profile,
    prefix: &str,
    cursor: Option<&str>,
    recursive: bool,
) -> Result<Page, String> {
    let client = client()?;
    if profile.provider == "qiniu" {
        let mut url = Url::parse("https://rsf.qiniuapi.com/list").expect("fixed Kodo endpoint");
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("bucket", profile.bucket.trim())
                .append_pair("limit", "500")
                .append_pair("prefix", prefix);
            if !recursive {
                query.append_pair("delimiter", "/");
            }
            if let Some(cursor) = cursor {
                query.append_pair("marker", cursor);
            }
        }
        let response = kodo_request(&client, profile, Method::GET, url)?
            .send()
            .await
            .map_err(network_error)?;
        let page: KodoPage =
            serde_json::from_str(&response_text(checked(response, "列举七牛对象").await?).await?)
                .map_err(|_| "七牛列表响应格式无效")?;
        return Ok(Page {
            files: page
                .items
                .into_iter()
                .map(|item| Object {
                    url: object_url(profile, &item.key).unwrap_or_default(),
                    key: item.key,
                    bytes: item.fsize,
                    version: item.hash,
                    modified: chrono::DateTime::from_timestamp_millis(item.put_time / 10_000)
                        .map(|time| time.to_rfc3339())
                        .unwrap_or_default(),
                })
                .collect(),
            folders: page.common_prefixes,
            next: page.marker.filter(|marker| !marker.is_empty()),
        });
    }

    let mut url = naming::bucket_url(profile)?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("list-type", "2")
            .append_pair("max-keys", "500")
            .append_pair("encoding-type", "url")
            .append_pair("prefix", prefix);
        if !recursive {
            query.append_pair("delimiter", "/");
        }
        if let Some(cursor) = cursor {
            query.append_pair("continuation-token", cursor);
        }
    }
    let response = s3_request(&client, profile, Method::GET, url)?
        .send()
        .await
        .map_err(network_error)?;
    let page: S3Page =
        quick_xml::de::from_str(&response_text(checked(response, "列举对象").await?).await?)
            .map_err(|_| "云端列表响应格式无效")?;
    if page.is_truncated
        && page
            .next_continuation_token
            .as_deref()
            .is_none_or(str::is_empty)
    {
        return Err("云端列表缺少下一页标记".into());
    }
    let encoded = page.encoding_type.as_deref() == Some("url");
    Ok(Page {
        files: page
            .files
            .into_iter()
            .map(|item| {
                let key = decode_key(item.key, encoded);
                Object {
                    url: object_url(profile, &key).unwrap_or_default(),
                    key,
                    bytes: item.size,
                    version: item.etag,
                    modified: item.last_modified,
                }
            })
            .collect(),
        folders: page
            .folders
            .into_iter()
            .map(|folder| decode_key(folder.prefix, encoded))
            .collect(),
        next: page
            .next_continuation_token
            .filter(|cursor| !cursor.is_empty()),
    })
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Stats {
    count: u64,
    bytes: u64,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct BucketStats {
    total: Stats,
    directories: BTreeMap<String, Stats>,
}

impl Stats {
    fn add(&mut self, bytes: u64) {
        self.count = self.count.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
    }
}

pub(crate) async fn stats(profile: &Profile, prefix: &str) -> Result<BucketStats, String> {
    let mut totals = BucketStats::default();
    let mut cursor = None;
    let mut seen = HashSet::new();
    loop {
        let page = list(profile, prefix, cursor.as_deref(), true).await?;
        for item in page.files {
            if item.bytes == 0 && item.key.ends_with('/') {
                continue;
            }
            totals.total.add(item.bytes);
            // 同一趟扫描聚合每个祖先目录，进入子目录时复用统计。
            for (index, _) in item.key.match_indices('/') {
                totals
                    .directories
                    .entry(item.key[..=index].to_string())
                    .or_default()
                    .add(item.bytes);
            }
        }
        let Some(next) = page.next else {
            return Ok(totals);
        };
        if !seen.insert(next.clone()) {
            return Err("云端分页标记重复".into());
        }
        cursor = Some(next);
    }
}

pub(crate) async fn delete(profile: &Profile, key: &str) -> Result<(), String> {
    object_url(profile, key)?;
    let client = client()?;
    let request = if profile.provider == "qiniu" {
        let entry = URL_SAFE.encode(format!("{}:{key}", profile.bucket.trim()));
        let url = Url::parse(&format!("https://rs.qiniuapi.com/delete/{entry}"))
            .map_err(|_| "删除路径无效")?;
        kodo_request(&client, profile, Method::POST, url)?
    } else {
        s3_request(
            &client,
            profile,
            Method::DELETE,
            naming::object_url(profile, key)?,
        )?
    };
    checked(request.send().await.map_err(network_error)?, "删除云端文件").await?;
    Ok(())
}

/// 缓存按实际桶和目录隔离，配置修改也不会恢复旧桶的数据。
pub(crate) fn metadata_prefix(profile: &Profile) -> String {
    let parts = [
        &profile.provider,
        &profile.id,
        &profile.endpoint,
        &profile.bucket,
        &profile.domain,
        &profile.access,
        &profile.region,
    ];
    let bytes = serde_json::to_vec(&(parts, profile.path_style)).expect("profile fields serialize");
    format!("cloud-meta-{:x}-", Sha256::digest(bytes))
}

pub(crate) fn metadata_path(store: &Store, profile: &Profile, kind: &str, prefix: &str) -> PathBuf {
    store.cache_dir().join(format!(
        "{}{kind}-{:x}.json",
        metadata_prefix(profile),
        Sha256::digest(prefix.as_bytes())
    ))
}

fn identity(profile: &Profile, object: &Object) -> (String, String) {
    let digest = |parts: &[&str]| {
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(parts).expect("strings serialize"))
        )
    };
    let key = digest(&[
        &profile.provider,
        &profile.id,
        &profile.endpoint,
        &profile.bucket,
        &profile.domain,
        &profile.access,
        &object.key,
    ]);
    let version = digest(&[&object.version, &object.modified, &object.bytes.to_string()]);
    (key, version)
}

fn cloud_thumbnail(profile: &Profile, key: &str) -> Option<Url> {
    let query = match profile.provider.as_str() {
        "qiniu" => "imageView2/2/w/320/h/320/q/75",
        "cos" => "imageMogr2/thumbnail/320x320",
        "oss" => "x-oss-process=image/resize,m_lfit,w_320,h_320",
        "bitiful" if !profile.domain.trim().is_empty() => "w=320&h=320&mode=clip&fmt=jpeg",
        "r2" if !profile.domain.trim().is_empty() => {
            let mut url = Url::parse(&object_url(profile, key).ok()?).ok()?;
            let source = url.path().to_owned();
            url.set_path(&format!(
                "/cdn-cgi/image/width=320,height=320,fit=scale-down,quality=75{source}"
            ));
            return Some(url);
        }
        _ => return None,
    };
    let mut url = Url::parse(&object_url(profile, key).ok()?).ok()?;
    url.set_query(Some(query));
    Some(if profile.provider == "qiniu" {
        kodo_private_url(profile, url)
    } else {
        url
    })
}

async fn original(client: &Client, profile: &Profile, object: &Object) -> Result<Response, String> {
    object_url(profile, &object.key)?;
    let request = if profile.provider == "qiniu" {
        let url = Url::parse(&object_url(profile, &object.key)?).map_err(|_| "对象链接无效")?;
        client.get(kodo_private_url(profile, url))
    } else {
        let request = s3_request(
            client,
            profile,
            Method::GET,
            naming::object_url(profile, &object.key)?,
        )?;
        if object.version.is_empty() {
            request
        } else {
            request.header(header::IF_MATCH, &object.version)
        }
    };
    checked(request.send().await.map_err(network_error)?, "读取云端图片").await
}

async fn bounded(mut response: Response, limit: usize) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err("图片超过自动加载大小上限".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if chunk.len() > limit - bytes.len() {
            return Err("图片超过自动加载大小上限".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn encode(bytes: Vec<u8>) -> Option<Vec<u8>> {
    tokio::task::spawn_blocking(move || thumbnail::cover(bytes))
        .await
        .ok()
        .flatten()
}

pub(crate) async fn cover(
    store: &Store,
    profile: &Profile,
    object: &Object,
    generation: u64,
) -> Result<PathBuf, String> {
    const ORIGINAL_LIMIT: usize = 16 * 1024 * 1024;
    object_url(profile, &object.key)?;
    let (key, version) = identity(profile, object);
    let path = store
        .cache_dir()
        .join(format!("cloud-cover-{key}-{version}.jpg"));
    if generation != store.cover_generation() {
        return Err("本地缓存已清理".into());
    }
    if path.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        return Ok(path);
    }
    let client = client()?;
    let mut cover = None;
    if let Some(url) = cloud_thumbnail(profile, &object.key) {
        if let Ok(response) = client
            .get(url)
            .header(header::CACHE_CONTROL, "no-cache")
            .send()
            .await
        {
            if response.status().is_success() {
                if let Ok(bytes) = bounded(response, 1024 * 1024).await {
                    cover = encode(bytes).await;
                }
            }
        }
    }
    let bytes = match cover {
        Some(bytes) => bytes,
        None => {
            if object.bytes > ORIGINAL_LIMIT as u64 {
                return Err("原图过大，无法自动生成封面".into());
            }
            encode(bounded(original(&client, profile, object).await?, ORIGINAL_LIMIT).await?)
                .await
                .ok_or("图片无法生成封面")?
        }
    };
    store.save_cloud_cover(generation, &path, &bytes)?;
    Ok(path)
}

/// 原文件流式写入目标目录内的临时文件，完整下载后才发布，且绝不覆盖同名文件。
pub(crate) async fn export(
    profile: &Profile,
    files: &[Object],
    destination: &std::path::Path,
) -> Result<crate::models::ExportResult, String> {
    if !destination.is_dir() {
        return Err("请选择有效的导出目录".into());
    }
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(network_error)?;
    let mut result = crate::models::ExportResult::default();
    for object in files {
        match export_object(&client, profile, object, destination).await {
            Ok(true) => result.exported += 1,
            Ok(false) => result.skipped += 1,
            Err(_) => result.failed += 1,
        }
    }
    Ok(result)
}

async fn export_object(
    client: &Client,
    profile: &Profile,
    object: &Object,
    destination: &std::path::Path,
) -> Result<bool, String> {
    use std::io::ErrorKind;
    use tokio::io::AsyncWriteExt;

    let name = object.key.rsplit('/').next().unwrap_or_default();
    if !matches!(std::path::Path::new(name).components().next(), Some(std::path::Component::Normal(value)) if value == name)
        || name.contains(['\\', '\0'])
        || (cfg!(windows) && (name.contains(':') || name.ends_with(['.', ' '])))
    {
        return Err("对象名称无法作为本地文件名".into());
    }
    let target = destination.join(name);
    if target.symlink_metadata().is_ok() {
        return Ok(false);
    }
    let mut response = original(client, profile, object).await?;
    let temporary =
        tempfile::NamedTempFile::new_in(destination).map_err(|_| "无法创建导出临时文件")?;
    let mut output =
        tokio::fs::File::from_std(temporary.reopen().map_err(|_| "无法打开导出临时文件")?);
    let mut written = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        written += chunk.len() as u64;
        if written > object.bytes {
            return Err("云端文件大小已变更，请刷新后再试".into());
        }
        output
            .write_all(&chunk)
            .await
            .map_err(|_| "无法写入导出文件")?;
    }
    if written != object.bytes {
        return Err("云端文件大小已变更或下载不完整".into());
    }
    output.flush().await.map_err(|_| "无法完成文件写入")?;
    drop(output);
    match temporary.persist_noclobber(target) {
        Ok(_) => Ok(true),
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(_) => Err("无法保存导出文件".into()),
    }
}

pub(crate) async fn preview(profile: &Profile, object: &Object) -> Result<String, String> {
    let client = client()?;
    let bytes = bounded(original(&client, profile, object).await?, 32 * 1024 * 1024).await?;
    let format = image::guess_format(&bytes).map_err(|_| "无法识别图片格式")?;
    Ok(format!(
        "data:{};base64,{}",
        format.to_mime_type(),
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn object_keys_and_versions_are_distinct() {
        assert_eq!(
            decode_key("a%2Bb%2F%E5%9B%BE.jpg".into(), true),
            "a+b/图.jpg"
        );
        let profile = crate::models::Settings::default().profiles.remove(0);
        let mut object = Object {
            key: "folder/cover.png".into(),
            bytes: 32,
            version: "a".into(),
            modified: String::new(),
            url: String::new(),
        };
        let first = identity(&profile, &object);
        object.version = "b".into();
        let second = identity(&profile, &object);
        assert_eq!(first.0, second.0);
        assert_ne!(first.1, second.1);
    }
}
