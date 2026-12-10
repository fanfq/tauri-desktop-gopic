import {
  GalleryDisplaySwitch,
  type GalleryDisplay,
} from "../components/GalleryDisplaySwitch";
import { useState } from "react";
import {
  ArrowClockwise,
  CaretRight,
  Check,
  CheckSquare,
  Cloud,
  Copy,
  DotsThree,
  DownloadSimple,
  Folder,
  Square,
  Trash,
} from "@phosphor-icons/react";
import { FileType } from "../components/FileType";
import { ImagePreview } from "../components/ImagePreview";
import { Modal, Photo, type Notify } from "../components/UI";
import { fileExtension, fileMarkdown, isImageFile } from "../domain/model";
import type { FileRecord, Profile, Scene } from "./model";
import {
  cloudPreviewBucketStats,
  cloudPreviewDirectory,
} from "./cloud-gallery";
import { Gallery } from "../pages/Gallery";
import { Select } from "../components/Select";

type CloudActions = {
  deleted: ReadonlySet<string>;
  onDelete: (profileId: string, ids: string[]) => void;
};

export function PreviewGallery({
  cloud,
  images,
  setImages,
  profile,
  scene,
  notify,
  deleted,
  onDelete,
}: {
  cloud: boolean;
  images: FileRecord[];
  setImages: (images: FileRecord[]) => void;
  profile?: Profile;
  scene: Scene;
  notify: Notify;
} & CloudActions) {
  return cloud ? (
    <CloudDirectory
      key={JSON.stringify([profile?.id, profile?.bucket, scene])}
      deleted={deleted}
      onDelete={onDelete}
      profile={profile}
      scene={scene}
      notify={notify}
    />
  ) : (
    <Gallery
      images={images}
      setImages={setImages}
      profile={profile}
      scene={scene}
      notify={notify}
    />
  );
}

function formatStorageSize(bytes: number) {
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(2)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(2)} KiB`;
  return `${bytes} B`;
}

function CloudDirectory({
  profile,
  scene,
  notify,
  deleted,
  onDelete,
}: {
  profile?: Profile;
  scene: Scene;
  notify: Notify;
} & CloudActions) {
  // 路径由对象键的前缀构成。切换配置时重新挂载，从新桶的根目录开始。
  const [path, setPath] = useState<string[]>([]);
  const [preview, setPreview] = useState<FileRecord>();
  const [format, setFormat] = useState("");
  const [display, setDisplay] = useState<GalleryDisplay>("grid");
  const [selected, setSelected] = useState<string[]>([]);
  const [menu, setMenu] = useState<string>();
  // 单文件操作使用自己的确认目标，保留用户已勾选的其他文件。
  const [deleteTargets, setDeleteTargets] = useState<FileRecord[]>([]);
  const navigate = (next: string[]) => {
    setPath(next);
    setMenu(undefined);
    setFormat("");
    setSelected([]);
  };
  const prefix = path.length ? `${path.join("/")}/` : "";
  const { folders, files } = cloudPreviewDirectory(
    profile?.id ?? "",
    prefix,
    deleted,
  );
  const unavailable = !profile || scene === "unconfigured";
  const ready = !unavailable && scene !== "error";
  const stats =
    scene === "empty"
      ? { count: 0, bytes: 0 }
      : cloudPreviewBucketStats(profile?.id ?? "", deleted);
  const empty = scene === "empty" || (!folders.length && !files.length);
  const directoryFiles = ready && scene !== "empty" ? files : [];
  const formatOf = (file: FileRecord) => fileExtension(file.name) || "__none";
  const formats = [...new Set(directoryFiles.map(formatOf))].sort();
  const visibleFiles =
    format && formats.includes(format)
      ? directoryFiles.filter((file) => formatOf(file) === format)
      : directoryFiles;
  const selectedFiles = visibleFiles.filter((file) =>
    selected.includes(file.id),
  );
  const allSelected =
    visibleFiles.length > 0 && selectedFiles.length === visibleFiles.length;
  // 筛选和路径切换清除选中项，避免把不可见文件加入删除请求。
  const deleteSelected = () => {
    if (!profile || !deleteTargets.length) return;
    const ids = deleteTargets.map((file) => file.id);
    onDelete(profile.id, ids);
    setSelected((current) => current.filter((id) => !ids.includes(id)));
    setDeleteTargets([]);
    notify(`已删除 ${ids.length} 个演示文件`);
  };
  const copy = (value: string) => {
    setMenu(undefined);
    void navigator.clipboard.writeText(value).then(
      () => notify("已复制演示内容"),
      () => notify("剪贴板不可用"),
    );
  };
  const refresh = () =>
    notify(scene === "error" ? "演示刷新失败" : "已刷新演示列表");

  return (
    <section
      data-display={display}
      className="gallery-layout flex min-h-0 w-full flex-1 flex-col"
      aria-label="云端文件"
    >
      {!unavailable && (
        <div className="gallery-toolbar mb-4 flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-solid border-b-line pb-3">
          <nav
            aria-label="存储桶路径"
            className="flex min-w-0 flex-wrap items-center gap-1.5 text-[13px]"
          >
            {path.length ? (
              <button
                className="text-button !text-[13px]"
                onClick={() => navigate([])}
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
                <CaretRight
                  size={13}
                  className="text-muted"
                  aria-hidden="true"
                />
                {index === path.length - 1 ? (
                  <span className="px-1 font-medium" aria-current="location">
                    {folder}
                  </span>
                ) : (
                  <button
                    className="text-button !text-[13px]"
                    onClick={() => navigate(path.slice(0, index + 1))}
                  >
                    {folder}
                  </button>
                )}
              </span>
            ))}
          </nav>
          <div className="ml-auto flex flex-wrap items-center justify-end gap-2.5">
            {ready && (
              <span className="text-[12px] text-muted" aria-live="polite">
                全桶 · {stats.count} 个文件 · {formatStorageSize(stats.bytes)}
              </span>
            )}
            <button className="button" onClick={refresh}>
              <ArrowClockwise size={16} /> 刷新
            </button>
          </div>
        </div>
      )}
      {ready && (
        <div className="gallery-toolbar mb-3 flex shrink-0 flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="text-[13px]" aria-live="polite">
              {visibleFiles.length === directoryFiles.length
                ? `当前目录 · ${directoryFiles.length} 个文件`
                : `${visibleFiles.length} / ${directoryFiles.length} 个文件`}
            </span>
            <Select
              label="云端文件格式筛选"
              variant="compact"
              value={formats.includes(format) ? format : ""}
              onChange={(value) => {
                setMenu(undefined);
                setFormat(value);
                setSelected([]);
              }}
              options={[
                { value: "", label: "全部格式" },
                ...formats.map((value) => ({
                  value,
                  label: value === "__none" ? "无扩展名" : value.toUpperCase(),
                })),
              ]}
            />
          </div>
          <div className="flex items-center gap-2.5">
            <button
              className="button"
              disabled={!visibleFiles.length}
              onClick={() =>
                setSelected(
                  allSelected ? [] : visibleFiles.map((file) => file.id),
                )
              }
            >
              {allSelected ? <CheckSquare size={16} /> : <Square size={16} />}
              {allSelected ? "取消全选" : "全选"}
            </button>
            <GalleryDisplaySwitch display={display} onChange={setDisplay} />
          </div>
        </div>
      )}
      {unavailable || scene === "error" || empty ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-3 text-muted">
          <Cloud size={40} />
          <strong>
            {unavailable
              ? "请选择已启用的云服务"
              : scene === "error"
                ? "无法读取存储桶"
                : "此目录为空"}
          </strong>
          {!unavailable && scene === "error" && (
            <p className="m-0 text-[13px]">
              请检查云配置及存储桶的对象列举权限。
            </p>
          )}
        </div>
      ) : (
        <div className="gallery-scroll min-h-0 flex-1 overflow-y-auto overflow-x-hidden p-0.5">
          {folders.length > 0 && (
            <div className="gallery-grid mb-4 grid grid-cols-[repeat(auto-fill,minmax(145px,1fr))] gap-3">
              {folders.map((folder) => {
                const folderStats = cloudPreviewBucketStats(
                  profile?.id ?? "",
                  deleted,
                  `${prefix}${folder}/`,
                );
                return (
                  <button
                    key={folder}
                    className="image-card flex min-h-12 items-center gap-2.5 p-3 text-left"
                    onClick={() => navigate([...path, folder])}
                  >
                    <Folder
                      className="shrink-0 text-accent"
                      size={23}
                      weight="duotone"
                    />{" "}
                    <span className="min-w-0">
                      <span className="block truncate">{folder}</span>
                      <small className="mt-1 block whitespace-nowrap text-[10px] text-muted">
                        {folderStats.count} 个文件 ·{" "}
                        {formatStorageSize(folderStats.bytes)}
                      </small>
                    </span>
                  </button>
                );
              })}
            </div>
          )}
          <div className="gallery-grid grid grid-cols-[repeat(auto-fill,_minmax(175px,_1fr))] gap-[17px] wide:grid-cols-[repeat(auto-fill,_minmax(200px,_1fr))] compact:gap-[13px] compact:grid-cols-[repeat(auto-fill,_minmax(160px,_1fr))] small-window:grid-cols-[repeat(auto-fill,_minmax(140px,_1fr))]">
            {visibleFiles.map((file) => (
              <article
                className={`image-card ${selected.includes(file.id) ? "selected" : ""}`}
                key={file.id}
              >
                <div className="image-cover relative h-[166px] overflow-hidden rounded-[7px_7px_0_0] wide:h-[190px] compact:h-[150px]">
                  {isImageFile(file) ? (
                    <button
                      className="image-open block h-full w-full bg-soft p-0"
                      aria-label={`预览 ${file.name}`}
                      onClick={() => setPreview(file)}
                    >
                      <Photo src={file.src} alt={file.name} />
                    </button>
                  ) : (
                    <div className="file-cover flex h-full items-center justify-center bg-soft text-accent">
                      <FileType name={file.name} />
                    </div>
                  )}
                  <button
                    className="select-image absolute left-2.5 top-2.5 grid place-items-center rounded bg-[#ffffffeb] p-0 text-[#8c98a7]"
                    aria-label={`选择 ${file.name}`}
                    aria-pressed={selected.includes(file.id)}
                    onClick={() =>
                      setSelected((current) =>
                        current.includes(file.id)
                          ? current.filter((id) => id !== file.id)
                          : [...current, file.id],
                      )
                    }
                  >
                    {selected.includes(file.id) ? (
                      <CheckSquare size={22} weight="fill" />
                    ) : (
                      <Square size={22} />
                    )}
                  </button>
                </div>
                <div className="image-meta relative p-[13px_35px_13px_12px]">
                  <strong title={file.name}>{file.name}</strong>
                  <small>
                    {file.size} <span>·</span> {file.date.slice(5, 10)}
                  </small>
                  <button
                    className="icon-button image-menu absolute right-[3px] top-[17px] h-[27px] w-[27px]"
                    aria-label={`${file.name} 更多操作`}
                    aria-expanded={menu === file.id}
                    onClick={() =>
                      setMenu(menu === file.id ? undefined : file.id)
                    }
                  >
                    <DotsThree size={22} weight="bold" />
                  </button>
                  {menu === file.id && (
                    <>
                      <button
                        className="menu-dismiss"
                        aria-label="关闭文件菜单"
                        onClick={() => setMenu(undefined)}
                      />
                      <div className="dropdown absolute right-[7px] top-12 z-[31] min-w-[170px] rounded-[7px] border border-solid border-line bg-surface p-[5px] shadow-[0_8px_30px_#0002]">
                        <button onClick={() => copy(file.url)}>
                          <Copy size={16} /> 复制链接
                        </button>
                        <button onClick={() => copy(fileMarkdown(file))}>
                          复制 Markdown
                        </button>
                        {isImageFile(file) && (
                          <button
                            onClick={() => copy(fileMarkdown(file, true))}
                          >
                            复制缩略 Markdown
                          </button>
                        )}
                        <hr />
                        <button
                          className="error-text !text-danger"
                          onClick={() => {
                            setMenu(undefined);
                            setDeleteTargets([file]);
                          }}
                        >
                          <Trash size={16} /> 删除云端文件
                        </button>
                      </div>
                    </>
                  )}
                </div>
              </article>
            ))}
          </div>
          <div className="page-footnote text-muted text-center text-[10px] mt-6 mb-2 leading-[1.8]">
            当前显示所选存储桶中的文件。删除操作会移除云端文件。
          </div>
        </div>
      )}
      {/* 与本地记录一致，批量栏固定在文件滚动区下方。 */}
      {selectedFiles.length > 0 && (
        <div className="batch-bar flex justify-between items-center gap-2.5 shrink-0 mt-[14px] bg-tint border border-solid border-[color-mix(in_srgb,_var(--primary)_20%,_var(--line))] rounded-[7px] p-[10px_13px] text-accent text-[11px] compact:flex-wrap">
          <span aria-live="polite">
            <Check size={16} />
            已选择 {selectedFiles.length} 个文件
          </span>
          <div className="ui-inline flex items-center gap-2.5">
            <button
              className="text-button"
              onClick={() =>
                notify(
                  `导出演示：已选择 ${selectedFiles.length} 个云端文件，桌面端可选择导出目录`,
                )
              }
            >
              <DownloadSimple size={16} /> 导出到目录
            </button>
            <button
              className="text-button error-text !text-danger"
              onClick={() => setDeleteTargets(selectedFiles)}
            >
              <Trash size={16} /> 删除云端文件
            </button>
            <button className="text-button" onClick={() => setSelected([])}>
              取消选择
            </button>
          </div>
        </div>
      )}
      {deleteTargets.length > 0 && profile && (
        <Modal title="删除云端文件" onClose={() => setDeleteTargets([])}>
          <div className="modal-body p-[22px] leading-[1.9]">
            <p>
              将从存储桶 <strong>{profile.bucket}</strong> 的{" "}
              <strong>/{prefix}</strong> 删除 {deleteTargets.length} 个文件。
            </p>
            <ul className="max-h-40 list-disc overflow-auto pl-5 [overflow-wrap:anywhere]">
              {deleteTargets.map((file) => (
                <li key={file.id}>{file.name}</li>
              ))}
            </ul>
            <p className="text-muted">
              当前为演示，确认后会从演示列表移除这些文件。
            </p>
          </div>
          <footer>
            <button className="button" onClick={() => setDeleteTargets([])}>
              取消
            </button>
            <button className="button danger" onClick={deleteSelected}>
              确认删除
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
