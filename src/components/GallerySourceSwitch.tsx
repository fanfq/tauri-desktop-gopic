import { Cloud, HardDrive } from "@phosphor-icons/react";

/** 桌面端和浏览器预览共用图床来源切换，选中样式沿用设置页的分段控件。 */
export function GallerySourceSwitch({
  cloud,
  onChange,
}: {
  cloud: boolean;
  onChange: (cloud: boolean) => void;
}) {
  return (
    <div
      className="theme-control !flex-nowrap shrink-0 self-stretch whitespace-nowrap text-[12px]"
      role="group"
      aria-label="图床来源"
    >
      <button
        type="button"
        className={!cloud ? "selected" : ""}
        aria-pressed={!cloud}
        onClick={() => onChange(false)}
      >
        <HardDrive size={17} /> 本地记录
      </button>
      <button
        type="button"
        className={cloud ? "selected" : ""}
        aria-pressed={cloud}
        onClick={() => onChange(true)}
      >
        <Cloud size={17} /> 云端存储
      </button>
    </div>
  );
}
