import type { TaskBoardTaskRow, TaskStatus } from "../../lib/types";

export type DatePreset = "all" | "7d" | "30d" | "90d" | "month" | "custom";

export type BoardSortKey =
  | "createdAt"
  | "execSeconds"
  | "leadSeconds"
  | "runCount"
  | "costUsd"
  | "priority";

export interface StatusVisual {
  label: string;
  color: string;
  barClass: string;
  badgeClass: string;
}

export const STATUS_VISUALS: Record<TaskStatus, StatusVisual> = {
  done: {
    label: "已完成",
    color: "#10b981",
    barClass: "bg-emerald-500",
    badgeClass: "bg-emerald-50 text-emerald-700 ring-1 ring-inset ring-emerald-200",
  },
  waiting_review: {
    label: "待审核",
    color: "#8b5cf6",
    barClass: "bg-violet-500",
    badgeClass: "bg-violet-50 text-violet-700 ring-1 ring-inset ring-violet-200",
  },
  running: {
    label: "执行中",
    color: "#3b82f6",
    barClass: "bg-blue-500",
    badgeClass: "bg-blue-50 text-blue-700 ring-1 ring-inset ring-blue-200",
  },
  todo: {
    label: "待办",
    color: "#94a3b8",
    barClass: "bg-slate-400",
    badgeClass: "bg-slate-100 text-slate-600 ring-1 ring-inset ring-slate-200",
  },
  failed: {
    label: "失败",
    color: "#f43f5e",
    barClass: "bg-rose-500",
    badgeClass: "bg-rose-50 text-rose-700 ring-1 ring-inset ring-rose-200",
  },
};

export const PRIORITY_VISUALS: Record<number, { label: string; badgeClass: string; barClass: string }> = {
  2: {
    label: "紧急",
    badgeClass: "bg-rose-50 text-rose-700 ring-1 ring-inset ring-rose-200",
    barClass: "bg-rose-500",
  },
  1: {
    label: "高优先",
    badgeClass: "bg-amber-50 text-amber-700 ring-1 ring-inset ring-amber-200",
    barClass: "bg-amber-500",
  },
  0: {
    label: "普通",
    badgeClass: "bg-slate-100 text-slate-600 ring-1 ring-inset ring-slate-200",
    barClass: "bg-slate-400",
  },
};

/** 把秒数格式化为紧凑易读的中文时长 */
export function formatDuration(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds <= 0) {
    return "0秒";
  }
  const total = Math.round(seconds);
  if (total < 60) {
    return `${total}秒`;
  }
  const days = Math.floor(total / 86400);
  const hours = Math.floor((total % 86400) / 3600);
  const mins = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  if (days > 0) {
    return hours > 0 ? `${days}天 ${hours}小时` : `${days}天`;
  }
  if (hours > 0) {
    return mins > 0 ? `${hours}小时 ${mins}分` : `${hours}小时`;
  }
  return secs > 0 ? `${mins}分 ${secs}秒` : `${mins}分`;
}

export function formatPercent(ratio: number): string {
  if (!Number.isFinite(ratio) || ratio <= 0) return "0%";
  const pct = Math.min(100, Math.max(0, ratio * 100));
  return pct >= 99.95 || pct % 1 < 0.05 ? `${Math.round(pct)}%` : `${pct.toFixed(1)}%`;
}

export function formatCompactTokens(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "0";
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(2)}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1)}K`;
  return String(Math.round(tokens));
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

export function toIsoDate(d: Date): string {
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

/** 根据时间预设返回 YYYY-MM-DD 起止日期 */
export function resolveDateRange(
  preset: DatePreset,
  now: Date = new Date(),
): { dateFrom: string | null; dateTo: string | null } {
  if (preset === "all" || preset === "custom") {
    return { dateFrom: null, dateTo: null };
  }
  const end = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const dateTo = toIsoDate(end);
  if (preset === "month") {
    const start = new Date(now.getFullYear(), now.getMonth(), 1);
    return { dateFrom: toIsoDate(start), dateTo };
  }
  const days = preset === "7d" ? 6 : preset === "30d" ? 29 : 89;
  const start = new Date(end);
  start.setDate(start.getDate() - days);
  return { dateFrom: toIsoDate(start), dateTo };
}

export function sortBoardTasks(
  tasks: TaskBoardTaskRow[],
  sortBy: BoardSortKey,
  asc: boolean,
): TaskBoardTaskRow[] {
  const dir = asc ? 1 : -1;
  return [...tasks].sort((a, b) => {
    let diff = 0;
    switch (sortBy) {
      case "execSeconds":
        diff = a.execSeconds - b.execSeconds;
        break;
      case "leadSeconds":
        diff = (a.leadSeconds ?? -1) - (b.leadSeconds ?? -1);
        break;
      case "runCount":
        diff = a.runCount - b.runCount;
        break;
      case "costUsd":
        diff = a.costUsd - b.costUsd;
        break;
      case "priority":
        diff = a.priority - b.priority;
        break;
      case "createdAt":
      default:
        diff = a.createdAt.localeCompare(b.createdAt);
        break;
    }
    if (diff !== 0) return diff * dir;
    return b.createdAt.localeCompare(a.createdAt);
  });
}

export function workDirShortName(path: string | null | undefined): string {
  if (!path) return "未指定目录";
  const cleaned = path.replace(/[\\/]+$/, "");
  if (!cleaned) return path;
  const parts = cleaned.split(/[\\/]/);
  return parts[parts.length - 1] || cleaned;
}
