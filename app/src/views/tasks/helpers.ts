import type { TaskItem, TaskRun, TagInfo } from "../../lib/types";

export type FilterKey = "all" | "todo" | "running" | "waiting_review" | "closed" | "failed";

export const FILTERS: Array<{ key: FilterKey; label: string }> = [
  { key: "all", label: "全部" },
  { key: "todo", label: "待办" },
  { key: "running", label: "执行中" },
  { key: "waiting_review", label: "待审核" },
  { key: "closed", label: "已完成" },
  // 失败是独立结局，不能并进已完成，否则用户会以为这些任务已经干完了
  { key: "failed", label: "失败" },
];

export type GroupKey = "date" | "pipeline" | "tag" | "workdir" | "none";

export const GROUP_OPTIONS: Array<{ key: GroupKey; label: string }> = [
  { key: "date", label: "按日期" },
  { key: "pipeline", label: "按流水线" },
  { key: "tag", label: "按标签" },
  { key: "workdir", label: "按目录" },
  { key: "none", label: "不分组" },
];

export type DetailTabKey = "artifacts" | "diff" | "attachments" | "history" | "log";

/** 未打标签的任务在「按标签」分组下的兜底分组 */
export const UNTAGGED_KEY = "__untagged__";

/** 未指定本地工作目录的任务在「按目录」分组下的兜底分组 */
export const NO_WORK_DIR_KEY = "__no_work_dir__";

/** 与后端 db::TASK_TAG_MAX / db::TAG_MAX_LEN 保持一致 */
export const TASK_TAG_MAX = 6;
export const TAG_NAME_MAX = 16;

/** 附件上限与后端 attachments::MAX_ATTACHMENT_BYTES 保持一致 */
export const ATTACHMENT_MAX_BYTES = 50 * 1024 * 1024;

export interface TaskGroup {
  key: string;
  label: string;
  tasks: TaskItem[];
  /** 分组标题的补充说明，例如工作目录的完整路径 */
  hint?: string;
}

/** 待上传附件：文件选择器给路径，粘贴 / 拖拽给 base64 内容 */
export interface PendingAttachment {
  key: string;
  name: string;
  size: number;
  path?: string;
  dataBase64?: string;
  /** 图片的 data URL，用于落库前的缩略图预览 */
  preview?: string;
}

/** 目录名只展示最后一段，完整路径放在 title 里，避免卡片被长路径撑开 */
export function workDirLabel(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || path;
}

export const WORK_DIR_HISTORY_KEY = "worksinan.workDirHistory";
export const WORK_DIR_HISTORY_MAX = 8;

/** 工作目录历史只存在本机，换机器不共享；读坏数据时退化成空列表 */
export function readWorkDirHistory(): string[] {
  try {
    const raw = window.localStorage.getItem(WORK_DIR_HISTORY_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((item): item is string => typeof item === "string" && item.trim() !== "")
      .map((item) => item.trim())
      .slice(0, WORK_DIR_HISTORY_MAX);
  } catch {
    return [];
  }
}

export function writeWorkDirHistory(list: string[]) {
  try {
    window.localStorage.setItem(WORK_DIR_HISTORY_KEY, JSON.stringify(list));
  } catch {
    // 本地存储不可用时只是少了历史列表，不影响任务本身
  }
}

/** 最近使用过的目录提到最前，重复项不追加 */
export function rememberWorkDir(path: string): string[] {
  const value = path.trim();
  if (!value) return readWorkDirHistory();
  const next = [
    value,
    ...readWorkDirHistory().filter((item) => item !== value),
  ].slice(0, WORK_DIR_HISTORY_MAX);
  writeWorkDirHistory(next);
  return next;
}

/** 任务列表里出现过的目录也并入历史，升级前用过的目录同样可选 */
export function mergeWorkDirHistory(paths: string[]): string[] {
  const current = readWorkDirHistory();
  const seen = new Set(current);
  const appended = paths
    .map((path) => path.trim())
    .filter((path) => {
      if (!path || seen.has(path)) return false;
      seen.add(path);
      return true;
    });
  if (appended.length === 0) return current;
  const next = [...current, ...appended].slice(0, WORK_DIR_HISTORY_MAX);
  writeWorkDirHistory(next);
  return next;
}

/**
 * 标签颜色由名称哈希决定：刷新、换机器都保持同色，也不需要把色值存进数据库。
 */
const TAG_COLORS = [
  "bg-indigo-50 text-indigo-700 ring-indigo-200",
  "bg-emerald-50 text-emerald-700 ring-emerald-200",
  "bg-amber-50 text-amber-700 ring-amber-200",
  "bg-sky-50 text-sky-700 ring-sky-200",
  "bg-rose-50 text-rose-700 ring-rose-200",
  "bg-violet-50 text-violet-700 ring-violet-200",
  "bg-teal-50 text-teal-700 ring-teal-200",
  "bg-orange-50 text-orange-700 ring-orange-200",
];

export function tagColorClass(name: string): string {
  let hash = 0;
  for (let i = 0; i < name.length; i += 1) {
    hash = (hash * 31 + name.charCodeAt(i)) >>> 0;
  }
  return TAG_COLORS[hash % TAG_COLORS.length];
}

/** 把 `2026-12-04` 转成「今天 · 12月4日」这类更好读的分组标题 */
export function formatDayLabel(day: string, now: Date = new Date()): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day);
  if (!match) return day || "未知日期";
  const year = Number(match[1]);
  const month = Number(match[2]);
  const date = Number(match[3]);
  const target = new Date(year, month - 1, date);
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const diffDays = Math.round((today.getTime() - target.getTime()) / 86400000);
  const short = `${month}月${date}日`;
  if (diffDays === 0) return `今天 · ${short}`;
  if (diffDays === 1) return `昨天 · ${short}`;
  if (diffDays > 1 && diffDays < 7) {
    const weekday = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"][target.getDay()];
    return `${weekday} · ${short}`;
  }
  return year === now.getFullYear() ? short : `${year}年${short}`;
}

export function progressStage(task: Pick<TaskItem, "status" | "progress">, toolMode?: string): string {
  if (task.status === "waiting_review") {
    return "等待审核";
  }
  if (toolMode === "cloud") {
    if (task.progress < 15) return "准备云端上下文";
    if (task.progress < 90) return "云端推理与工具调用中";
    return "写入产物中";
  }
  // 桌面任务在外部应用里执行：刚派发时处于「等待接手」，之后由 AI 的 MCP 上报
  // 或产物落盘兜底推进真实进度，不再固定停在 50%
  if (toolMode === "desktop") {
    if (task.progress < 15) return "等待接手";
    if (task.progress < 90) return "桌面工具执行中";
    return "收尾中";
  }
  if (task.progress < 10) return "准备上下文";
  if (task.progress < 90) return "执行中";
  return "收尾中";
}

export function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || path;
}

export function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error ?? new Error("读取文件失败"));
    reader.readAsDataURL(file);
  });
}

export function formatSize(size: number): string {
  if (size >= 1024 * 1024) return `${(size / 1024 / 1024).toFixed(1)} MB`;
  if (size >= 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${size} B`;
}

export function runDuration(run: Pick<TaskRun, "startedAt" | "finishedAt">): string {
  if (!run.startedAt || !run.finishedAt) return "—";
  const start = new Date(run.startedAt.replace(" ", "T")).getTime();
  const end = new Date(run.finishedAt.replace(" ", "T")).getTime();
  if (Number.isNaN(start) || Number.isNaN(end)) return "—";
  const seconds = Math.max(0, Math.round((end - start) / 1000));
  return seconds >= 60
    ? `${Math.floor(seconds / 60)}m ${seconds % 60}s`
    : `${seconds}s`;
}

/**
 * 分组只对「已加载的这一批」生效：日期分组下任务本身按创建时间倒序返回，
 * 所以日期段天然连续；标签分组下任务只归入首个标签，目录分组按任务选定的本地目录归类。
 */
export function groupTasks(
  tasks: TaskItem[],
  groupBy: GroupKey,
  tagOptions: TagInfo[],
  now: Date = new Date(),
): TaskGroup[] {
  if (groupBy === "none" || tasks.length === 0) return [];
  if (groupBy === "date") {
    const buckets = new Map<string, TaskItem[]>();
    for (const task of tasks) {
      const day = (task.createdAt || "").slice(0, 10);
      const list = buckets.get(day);
      if (list) list.push(task);
      else buckets.set(day, [task]);
    }
    return [...buckets.entries()].map(([day, items]) => ({
      key: `day-${day || "unknown"}`,
      label: formatDayLabel(day, now),
      tasks: items,
    }));
  }
  if (groupBy === "workdir") {
    const buckets = new Map<string, TaskItem[]>();
    for (const task of tasks) {
      const key = task.workDir?.trim() || NO_WORK_DIR_KEY;
      const list = buckets.get(key);
      if (list) list.push(task);
      else buckets.set(key, [task]);
    }
    return [...buckets.entries()]
      .sort((a, b) => {
        if (a[0] === NO_WORK_DIR_KEY) return 1;
        if (b[0] === NO_WORK_DIR_KEY) return -1;
        return b[1].length - a[1].length || a[0].localeCompare(b[0], "zh-CN");
      })
      .map(([key, items]) => ({
        key: `workdir-${key}`,
        label: key === NO_WORK_DIR_KEY ? "未指定目录" : workDirLabel(key),
        hint: key === NO_WORK_DIR_KEY ? undefined : key,
        tasks: items,
      }));
  }
  const buckets = new Map<string, TaskItem[]>();
  for (const task of tasks) {
    const key = task.tags && task.tags.length > 0 ? task.tags[0] : UNTAGGED_KEY;
    const list = buckets.get(key);
    if (list) list.push(task);
    else buckets.set(key, [task]);
  }
  const order = tagOptions.map((tag) => tag.name);
  const rank = (key: string) => {
    const index = order.indexOf(key);
    return index >= 0 ? index : Number.MAX_SAFE_INTEGER;
  };
  return [...buckets.entries()]
    .sort((a, b) => {
      if (a[0] === UNTAGGED_KEY) return 1;
      if (b[0] === UNTAGGED_KEY) return -1;
      return rank(a[0]) - rank(b[0]) || a[0].localeCompare(b[0], "zh-CN");
    })
    .map(([key, items]) => ({
      key: `tag-${key}`,
      label: key === UNTAGGED_KEY ? "未分类" : key,
      tasks: items,
    }));
}
