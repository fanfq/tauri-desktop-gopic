import { GridFour, ListBullets } from "@phosphor-icons/react";

export type GalleryDisplay = "grid" | "list";

/** 只切换呈现方式，文件卡片及其操作状态由原视图保留。 */
export function GalleryDisplaySwitch({
  display,
  onChange,
}: {
  display: GalleryDisplay;
  onChange: (display: GalleryDisplay) => void;
}) {
  return (
    <div
      className="theme-control !flex-nowrap [&>button]:!min-h-[27px] [&>button]:!py-0"
      role="group"
      aria-label="文件展示方式"
    >
      <button
        type="button"
        title="宫格"
        aria-label="宫格"
        aria-pressed={display === "grid"}
        className={display === "grid" ? "selected" : ""}
        onClick={() => onChange("grid")}
      >
        <GridFour size={16} />
      </button>
      <button
        type="button"
        title="列表"
        aria-label="列表"
        aria-pressed={display === "list"}
        className={display === "list" ? "selected" : ""}
        onClick={() => onChange("list")}
      >
        <ListBullets size={16} />
      </button>
    </div>
  );
}
