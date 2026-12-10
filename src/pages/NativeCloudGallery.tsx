import {
  GalleryDisplaySwitch,
  type GalleryDisplay,
} from "../components/GalleryDisplaySwitch";
import { useEffect, useRef, useState } from "react";
import {
  ArrowClockwise,
  CaretRight,
  Check,
  CheckSquare,
  Copy,
  DotsThree,
  DownloadSimple,
  Folder,
  Square,
  Trash,
} from "@phosphor-icons/react";
import { FileType } from "../components/FileType";
import { ImagePreview } from "../components/ImagePreview";
import { Select } from "../components/Select";
import { Modal, Photo, type Notify } from "../components/UI";
import {
  fileExtension,
  fileMarkdown,
  isImageFile,
  type FileRecord,
  type Profile,
} from "../domain/model";
import {
  native,
  type CloudObject,
  type CloudObjectPage,
} from "../services/native";

function size(bytes: number): string {
  if (bytes >= 1024 ** 4) return `${(bytes / 1024 ** 4).toFixed(2)} TiB`;
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GiB`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(2)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(2)} KiB`;
  return `${bytes} B`;
}

function record(file: CloudObject, profileId: string, src = ""): FileRecord {
  return {
    id: file.key,
    profileId,
    name: file.key.slice(file.key.lastIndexOf("/") + 1) || file.key,
    date: file.modified,
    size: size(file.bytes),
    sizeBytes: file.bytes,
    src,
    url: file.url,
  };
}

function CloudCover({
  file,
  profileId,
  onPreview,
}: {
  file: CloudObject;
  profileId: string;
  onPreview: () => void;
}) {
  const target = useRef<HTMLButtonElement>(null);
  const [src, setSrc] = useState("");
  const name = record(file, profileId).name;
  // 只有进入滚动容器的可视区域才请求封面。封面独立于列表刷新。
  useEffect(() => {
    const element = target.current;
    if (!element) return;
    let active = true;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry.isIntersecting) return;
        observer.disconnect();
        void native.cloudCover(profileId, file).then(
          (url) => {
            if (active) setSrc(url);
          },
          () => {},
        );
      },
      { root: element.closest(".gallery-scroll") },
    );
    observer.observe(element);
    return () => {
      active = false;
      observer.disconnect();
    };
    // 父组件用对象键、ETag、修改时间和大小作为 key；同版本的刷新保留封面。
  }, [profileId, file.key, file.version, file.modified, file.bytes]);
  return (
    <button
      ref={target}
      className="image-open block h-full w-full bg-soft p-0"
      aria-label={`预览 ${name}`}
      onClick={onPreview}
    >
      {src ? (
        <Photo src={src} alt={name} />
      ) : (
        <span className="file-cover grid h-full place-items-center text-accent">
          <FileType name={name} />
        </span>
      )}
    </button>
  );
}

export function NativeCloudGallery({
  profile,
  notify,
}: {
  profile?: Profile;
  notify: Notify;
}) {
  const [prefix, setPrefix] = useState("");
  const [listing, setListing] = useState<CloudObjectPage>();
  const [stats, setStats] =
    useState<Awaited<ReturnType<typeof native.cloudStats>>>();
  const [statsFailed, setStatsFailed] = useState(false);
  const [listError, setListError] = useState("");
  const [refresh, setRefresh] = useState(0);
  const [busy, setBusy] = useState(false);
  const [extension, setExtension] = useState("");
  const [display, setDisplay] = useState<GalleryDisplay>("grid");
  const [selected, setSelected] = useState<string[]>([]);
  const [menu, setMenu] = useState<string>();
  const [preview, setPreview] = useState<FileRecord>();
  const [targets, setTargets] = useState<CloudObject[]>([]);
  const [exporting, setExporting] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteErrors, setDeleteErrors] = useState<string[]>([]);
  const listEpoch = useRef(0);
  const scroll = useRef<HTMLDivElement>(null);
  const previewEpoch = useRef(0);
  const profileId = profile?.id;

  useEffect(() => {
    if (!profileId) return;
    const epoch = ++listEpoch.current;
    setBusy(true);
    setListError("");
    // 缓存与网络并行。使用现有值优先，避免慢磁盘响应覆盖已经同步的数据。
    void native.cachedCloudObjects(profileId, prefix).then(
      (cached) => {
        if (cached && epoch === listEpoch.current)
          setListing((current) => current ?? cached);
      },
      () => {},
    );
    void native
      .listCloudObjects(profileId, prefix)
      .then(
        (page) => {
          if (epoch === listEpoch.current) setListing(page);
        },
        (error: unknown) => {
          if (epoch === listEpoch.current)
            setListError(`同步未完成：${String(error)}`);
        },
      )
      .finally(() => {
        if (epoch === listEpoch.current) setBusy(false);
      });
    return () => {
      listEpoch.current++;
    };
  }, [profileId, prefix, refresh]);

  useEffect(() => {
    if (!profileId) return;
    let active = true;
    setStatsFailed(false);
    void native.cachedCloudStats(profileId).then(
      (cached) => {
        if (active && cached) setStats((current) => current ?? cached);
      },
      () => {},
    );
    void native.cloudStats(profileId).then(
      (result) => {
        if (active) setStats(result);
      },
      () => {
        if (active) setStatsFailed(true);
      },
    );
    // 上次统计继续可见，后台只传元数据，目录切换会复用桶扫描结果。
    return () => {
      active = false;
    };
  }, [profileId, refresh]);

  useEffect(
    () => () => {
      previewEpoch.current++;
    },
    [],
  );

  const navigate = (next: string) => {
    if (prefix === next) return;
    listEpoch.current++;
    previewEpoch.current++;
    setListing(undefined);
    setSelected([]);
    setExtension("");
    setMenu(undefined);
    setDeleteErrors([]);
    setPrefix(next);
    scroll.current?.scrollTo(0, 0);
  };

  const more = async () => {
    if (!profileId || !listing?.next || busy) return;
    const epoch = listEpoch.current;
    setBusy(true);
    setListError("");
    try {
      const page = await native.listCloudObjects(
        profileId,
        prefix,
        listing.next,
      );
      if (epoch !== listEpoch.current) return;
      if (page.next === listing.next) throw new Error("云端分页标记重复");
      setListing({
        ...page,
        files: [
          ...new Map(
            [...listing.files, ...page.files].map((file) => [file.key, file]),
          ).values(),
        ],
        folders: [...new Set([...listing.folders, ...page.folders])],
      });
    } catch (error) {
      if (epoch === listEpoch.current) setListError(String(error));
    } finally {
      if (epoch === listEpoch.current) setBusy(false);
    }
  };

  const showPreview = async (object: CloudObject) => {
    if (!profileId) return;
    const epoch = ++previewEpoch.current;
    try {
      const src = await native.previewCloudObject(profileId, object);
      if (epoch === previewEpoch.current)
        setPreview(record(object, profileId, src));
    } catch (error) {
      if (epoch === previewEpoch.current) notify(String(error));
    }
  };

  const copy = (value: string) => {
    setMenu(undefined);
    void native.copy(value).then(
      () => notify("已复制到剪贴板"),
      (error: unknown) => notify(String(error)),
    );
  };

  const exportFiles = async (files: CloudObject[]) => {
    if (!profileId || exporting || !files.length) return;
    // 点击时固定选中对象，随后切换筛选或选择不会改变本次导出范围。
    setExporting(true);
    try {
      const result = await native.exportCloudObjects(profileId, files);
      if (result) {
        notify(
          `已导出 ${result.exported} 个文件 · 跳过 ${result.skipped} 个同名文件 · 失败 ${result.failed} 个`,
        );
      }
    } catch (error) {
      notify(String(error));
    } finally {
      setExporting(false);
    }
  };

  const remove = async () => {
    if (!profileId || deleting || !targets.length) return;
    setDeleting(true);
    try {
      const results = await native.deleteCloudObjects(
        profileId,
        targets.map((file) => file.key),
      );
      const removed = new Set(
        results.filter(([, error]) => !error).map(([key]) => key),
      );
      const failures = results.flatMap(([key, error]) =>
        error ? [`${key} · ${error}`] : [],
      );
      setDeleteErrors(failures);
      setSelected((items) => items.filter((key) => !removed.has(key)));
      setTargets([]);
      setListing(
        (current) =>
          current && {
            ...current,
            files: current.files.filter((file) => !removed.has(file.key)),
          },
      );
      setRefresh((value) => value + 1);
      if (removed.size) notify(`已删除 ${removed.size} 个云端文件`);
    } catch (error) {
      notify(String(error));
    } finally {
      setDeleting(false);
    }
  };

  if (!profile || !profileId)
    return (
      <div className="mx-auto my-auto text-muted">请选择已启用的云服务</div>
    );
  const path = prefix ? prefix.slice(0, -1).split("/") : [];
  const files = (listing?.files ?? []).filter(
    (file) => !(file.bytes === 0 && file.key.endsWith("/")),
  );
  const format = (file: CloudObject) =>
    fileExtension(file.key.slice(file.key.lastIndexOf("/") + 1)) || "__none";
  const formats = [...new Set(files.map(format))].sort();
  const visible = extension
    ? files.filter((file) => format(file) === extension)
    : files;
  const selectedFiles = visible.filter((file) => selected.includes(file.key));
  const allSelected =
    visible.length > 0 && visible.length === selectedFiles.length;
  return (
    <section
      data-display={display}
      className="gallery-layout flex min-h-0 w-full flex-1 flex-col"
      aria-label="云端文件"
    >
      <div className="gallery-toolbar mb-4 flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-solid border-b-line pb-3">
        <nav
          aria-label="存储桶路径"
          className="flex min-w-0 flex-wrap items-center gap-1.5 text-[13px]"
        >
          {path.length ? (
            <button
              className="text-button !text-[13px]"
              onClick={() => navigate("")}
            >
              {profile.bucket}
            </button>
          ) : (
            <span className="px-1 font-medium" aria-current="location">
              {profile.bucket}
            </span>
          )}
          {path.map((folder, index) => (
            <span key={index} className="flex items-center gap-1.5">
              <CaretRight size={13} className="text-muted" aria-hidden="true" />
              {index === path.length - 1 ? (
                <span className="px-1 font-medium" aria-current="location">
                  {folder || "/"}
                </span>
              ) : (
                <button
                  className="text-button !text-[13px]"
                  onClick={() =>
                    navigate(`${path.slice(0, index + 1).join("/")}/`)
                  }
                >
                  {folder || "/"}
                </button>
              )}
            </span>
          ))}
        </nav>
        <div className="ml-auto flex flex-wrap items-center justify-end gap-2.5">
          <span className="text-[12px] text-muted" aria-live="polite">
            {stats
              ? `全桶 · ${stats.total.count} 个文件 · ${size(stats.total.bytes)}`
              : statsFailed
                ? "全桶统计不可用"
                : "正在统计全桶…"}
            {stats && statsFailed && " · 更新失败"}
          </span>
          <button
            className="button"
            disabled={busy || deleting}
            onClick={() => setRefresh((value) => value + 1)}
          >
            <ArrowClockwise size={16} /> 刷新
          </button>
        </div>
      </div>
      <div className="gallery-toolbar mb-3 flex shrink-0 flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2.5">
          <span className="text-[13px]" aria-live="polite">
            {extension
              ? `${visible.length} / ${files.length} 个文件`
              : `当前目录 · ${listing?.next ? "已加载 " : ""}${files.length} 个文件`}
          </span>
          <Select
            label="云端文件格式筛选"
            variant="compact"
            value={extension}
            onChange={(value) => {
              setSelected([]);
              setMenu(undefined);
              setExtension(value);
            }}
            options={[
              { value: "", label: "全部格式" },
              ...[
                ...new Set([...formats, ...(extension ? [extension] : [])]),
              ].map((value) => ({
                value,
                label: value === "__none" ? "无扩展名" : value.toUpperCase(),
              })),
            ]}
          />
        </div>
        <div className="flex items-center gap-2.5">
          <button
            className="button"
            disabled={!visible.length}
            onClick={() =>
              setSelected(allSelected ? [] : visible.map((file) => file.key))
            }
          >
            {allSelected ? <CheckSquare size={16} /> : <Square size={16} />}
            {allSelected ? "取消全选" : "全选"}
          </button>
          <GalleryDisplaySwitch display={display} onChange={setDisplay} />
        </div>
      </div>
      <div
        ref={scroll}
        className="gallery-scroll min-h-0 flex-1 overflow-y-auto overflow-x-hidden p-0.5"
      >
        {listError && (
          <p role="alert" className="text-danger">
            {listError}
          </p>
        )}
        {deleteErrors.length > 0 && (
          <ul role="alert" className="text-danger">
            {deleteErrors.map((error) => (
              <li key={error}>{error}</li>
            ))}
          </ul>
        )}
        {!listing && busy && (
          <p role="status" className="text-muted">
            正在读取云端文件…
          </p>
        )}
        {listing && !busy && !visible.length && !listing.folders.length && (
          <p className="text-muted">
            {extension ? "没有符合筛选条件的文件" : "此目录为空"}
          </p>
        )}
        {!!listing?.folders.length && (
          <div className="gallery-grid mb-4 grid grid-cols-[repeat(auto-fill,minmax(145px,1fr))] gap-3">
            {listing.folders.map((folder) => {
              const summary = stats?.directories[folder];
              return (
                <button
                  key={folder}
                  className="image-card flex min-h-12 items-center gap-2.5 p-3 text-left"
                  onClick={() => navigate(folder)}
                >
                  <Folder
                    className="shrink-0 text-accent"
                    size={23}
                    weight="duotone"
                  />
                  <span className="min-w-0">
                    <span className="block truncate">
                      {folder.slice(prefix.length, -1) || "/"}
                    </span>
                    <small className="mt-1 block text-[10px] text-muted">
                      {summary
                        ? `${summary.count} 个文件 · ${size(summary.bytes)}`
                        : stats
                          ? "0 个文件 · 0 B"
                          : statsFailed
                            ? "统计不可用"
                            : "统计中…"}
                    </small>
                  </span>
                </button>
              );
            })}
          </div>
        )}
        <div className="gallery-grid grid grid-cols-[repeat(auto-fill,_minmax(175px,_1fr))] gap-[17px] wide:grid-cols-[repeat(auto-fill,_minmax(200px,_1fr))] compact:gap-[13px] compact:grid-cols-[repeat(auto-fill,_minmax(160px,_1fr))] small-window:grid-cols-[repeat(auto-fill,_minmax(140px,_1fr))]">
          {visible.map((file) => {
            const item = record(file, profileId);
            return (
              <article
                className={`image-card ${selected.includes(file.key) ? "selected" : ""}`}
                key={file.key}
              >
                <div className="image-cover relative h-[166px] overflow-hidden rounded-[7px_7px_0_0] wide:h-[190px] compact:h-[150px]">
                  {isImageFile(item) ? (
                    <CloudCover
                      key={JSON.stringify([
                        file.key,
                        file.version,
                        file.modified,
                        file.bytes,
                      ])}
                      file={file}
                      profileId={profileId}
                      onPreview={() => void showPreview(file)}
                    />
                  ) : (
                    <div className="file-cover grid h-full place-items-center bg-soft text-accent">
                      <FileType name={item.name} />
                    </div>
                  )}
                  <button
                    className="select-image absolute left-2.5 top-2.5 grid place-items-center rounded bg-[#ffffffeb] p-0 text-[#8c98a7]"
                    aria-label={`选择 ${item.name}`}
                    aria-pressed={selected.includes(file.key)}
                    onClick={() =>
                      setSelected((current) =>
                        current.includes(file.key)
                          ? current.filter((key) => key !== file.key)
                          : [...current, file.key],
                      )
                    }
                  >
                    {selected.includes(file.key) ? (
                      <CheckSquare size={22} weight="fill" />
                    ) : (
                      <Square size={22} />
                    )}
                  </button>
                </div>
                <div className="image-meta relative p-[13px_35px_13px_12px]">
                  <strong title={item.name}>{item.name}</strong>
                  <small>
                    {item.size}{" "}
                    {item.date && (
                      <>
                        <span>·</span> {item.date.slice(5, 10)}
                      </>
                    )}
                  </small>
                  <button
                    className="icon-button image-menu absolute right-[3px] top-[17px] h-[27px] w-[27px]"
                    aria-label={`${item.name} 更多操作`}
                    aria-expanded={menu === file.key}
                    onClick={() =>
                      setMenu(menu === file.key ? undefined : file.key)
                    }
                  >
                    <DotsThree size={22} weight="bold" />
                  </button>
                  {menu === file.key && (
                    <>
                      <button
                        className="menu-dismiss"
                        aria-label="关闭文件菜单"
                        onClick={() => setMenu(undefined)}
                      />
                      <div className="dropdown absolute right-[7px] top-12 z-[31] min-w-[170px] rounded-[7px] border border-solid border-line bg-surface p-[5px] shadow-[0_8px_30px_#0002]">
                        <button
                          disabled={!item.url}
                          onClick={() => copy(item.url)}
                        >
                          <Copy size={16} /> 复制链接
                        </button>
                        <button
                          disabled={!item.url}
                          onClick={() => copy(fileMarkdown(item))}
                        >
                          复制 Markdown
                        </button>
                        {isImageFile(item) && (
                          <button
                            disabled={!item.url}
                            onClick={() => copy(fileMarkdown(item, true))}
                          >
                            复制缩略 Markdown
                          </button>
                        )}
                        <hr />
                        <button
                          className="error-text !text-danger"
                          onClick={() => {
                            setMenu(undefined);
                            setTargets([file]);
                          }}
                        >
                          <Trash size={16} /> 删除云端文件
                        </button>
                      </div>
                    </>
                  )}
                </div>
              </article>
            );
          })}
        </div>
        {listing?.next && (
          <div className="gallery-grid mt-4">
            <button
              className="button"
              disabled={busy}
              onClick={() => void more()}
            >
              加载更多
            </button>
          </div>
        )}
        <div className="page-footnote text-muted text-center text-[10px] mt-6 mb-2 leading-[1.8]">
          当前显示所选存储桶中的文件。删除操作会移除云端文件。
        </div>
      </div>
      {selectedFiles.length > 0 && (
        <div className="batch-bar mt-[14px] flex shrink-0 items-center justify-between gap-2.5 rounded-[7px] border border-solid border-[color-mix(in_srgb,_var(--primary)_20%,_var(--line))] bg-tint p-[10px_13px] text-[11px] text-accent compact:flex-wrap">
          <span aria-live="polite">
            <Check size={16} /> 已选择 {selectedFiles.length} 个文件
          </span>
          <div className="ui-inline flex items-center gap-2.5">
            <button
              className="text-button"
              disabled={exporting}
              onClick={() => void exportFiles(selectedFiles)}
            >
              <DownloadSimple size={16} />
              {exporting ? "正在导出…" : "导出到目录"}
            </button>
            <button
              className="text-button error-text !text-danger"
              onClick={() => setTargets(selectedFiles)}
            >
              <Trash size={16} /> 删除云端文件
            </button>
            <button className="text-button" onClick={() => setSelected([])}>
              取消选择
            </button>
          </div>
        </div>
      )}
      {targets.length > 0 && (
        <Modal
          title="删除云端文件"
          onClose={() => {
            if (!deleting) setTargets([]);
          }}
        >
          <div className="modal-body p-[22px] leading-[1.9]">
            <p>
              将从存储桶 <strong>{profile.bucket}</strong> 的{" "}
              <strong>/{prefix}</strong> 删除 {targets.length} 个文件。
            </p>
            <ul className="max-h-40 list-disc overflow-auto pl-5 [overflow-wrap:anywhere]">
              {targets.map((file) => (
                <li key={file.key}>{record(file, profileId).name}</li>
              ))}
            </ul>
          </div>
          <footer>
            <button
              className="button"
              disabled={deleting}
              onClick={() => setTargets([])}
            >
              取消
            </button>
            <button
              className="button danger"
              disabled={deleting}
              onClick={() => void remove()}
            >
              {deleting ? "正在删除…" : "确认删除"}
            </button>
          </footer>
        </Modal>
      )}
      {preview && (
        <ImagePreview
          file={preview}
          onClose={() => setPreview(undefined)}
          onCopy={() => copy(preview.url)}
        />
      )}
    </section>
  );
}
