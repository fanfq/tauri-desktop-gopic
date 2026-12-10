import { initialFiles, type FileRecord } from "./model.ts";

// 云端示例独立于本地记录，展示桶根目录和上传前缀之外的对象。
const cloudObjects = [
  ...initialFiles.map((item) => ({
    item,
    key: `images/${item.name}`,
  })),
  ...[
    [0, "封面.jpg"],
    [3, "活动素材.webp"],
    [8, "产品说明.pdf"],
    [9, "archive/2025/素材备份.zip"],
    [2, "shared/品牌图片.jpg"],
  ].map(([index, path]) => {
    const key = String(path);
    const item = initialFiles[Number(index)];
    return {
      key,
      item: {
        ...item,
        id: key,
        name: key.split("/").pop()!,
        url: `https://cdn.example.com/${key.split("/").map(encodeURIComponent).join("/")}`,
      },
    };
  }),
];

// 列表与全桶统计使用同一批仍存在的对象，模拟删除后两处数值同步。
function bucketObjects(profileId: string, deleted?: ReadonlySet<string>) {
  return cloudObjects.filter(
    ({ item }) =>
      item.profileId === profileId && !deleted?.has(`${profileId}:${item.id}`),
  );
}

export function cloudPreviewBucketStats(
  profileId: string,
  deleted?: ReadonlySet<string>,
  prefix = "",
) {
  // 目录前缀包含结尾分隔符，统计包含下级目录但不会匹配同名开头的目录。
  const objects = bucketObjects(profileId, deleted).filter(({ key }) =>
    key.startsWith(prefix),
  );
  const bytes = objects.reduce((total, { item }) => {
    // 旧演示文件只有格式化大小，将其转换为字节后再累加。
    const [amount, unit] = item.size.split(" ");
    const unitBytes = unit === "MB" ? 1024 ** 2 : 1024;
    return total + (item.sizeBytes ?? Math.round(Number(amount) * unitBytes));
  }, 0);
  return { count: objects.length, bytes };
}

export function cloudPreviewDirectory(
  profileId: string,
  prefix: string,
  deleted?: ReadonlySet<string>,
) {
  const folders = new Set<string>();
  const files: FileRecord[] = [];
  for (const { item, key } of bucketObjects(profileId, deleted)) {
    // 删除对象后重新按剩余对象推导目录，空的虚拟目录会自然消失。
    if (!key.startsWith(prefix)) continue;
    const relative = key.slice(prefix.length);
    const delimiter = relative.indexOf("/");
    if (delimiter === -1) files.push(item);
    else folders.add(relative.slice(0, delimiter));
  }
  return { folders: [...folders].sort(), files };
}
