import type { TaskStatus } from "./types";

export function cn(...values: Array<string | false | null | undefined>): string {
  return values.filter(Boolean).join(" ");
}

export function errText(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  try {
    return JSON.stringify(error);
  } catch {
    return String(error);
  }
}

export function formatTime(value?: string | null): string {
  if (!value) return "—";
  return value;
}

export function formatNumber(value: number): string {
  return new Intl.NumberFormat("zh-CN").format(value);
}

export function formatUsd(value: number): string {
  return `$${value.toFixed(value >= 10 ? 2 : 4)}`;
}

export function parseTags(tags: string): string[] {
  return tags
    .split(/[,，]/)
    .map((t) => t.trim())
    .filter(Boolean);
}

export function stripFrontmatter(text: string): string {
  const normalized = text.replace(/\r\n/g, "\n");
  if (normalized.startsWith("---\n")) {
    const end = normalized.indexOf("\n---", 4);
    if (end >= 0) {
      return normalized.slice(end + 4).replace(/^\n+/, "");
    }
  }
  return normalized;
}

export const TASK_STATUS_META: Record<
  TaskStatus,
  { label: string; badge: string; dot: string }
> = {
  todo: {
    label: "待办",
    badge: "bg-slate-100 text-slate-600 ring-slate-200",
    dot: "bg-slate-400",
  },
  queued: {
    label: "排队中",
    badge: "bg-amber-50 text-amber-700 ring-amber-200",
    dot: "bg-amber-500",
  },
  running: {
    label: "执行中",
    badge: "bg-blue-50 text-blue-700 ring-blue-200",
    dot: "bg-blue-500 animate-pulse",
  },
  waiting_review: {
    label: "待审核",
    badge: "bg-violet-50 text-violet-700 ring-violet-200",
    dot: "bg-violet-500",
  },
  done: {
    label: "已完成",
    badge: "bg-emerald-50 text-emerald-700 ring-emerald-200",
    dot: "bg-emerald-500",
  },
  failed: {
    label: "失败",
    badge: "bg-rose-50 text-rose-700 ring-rose-200",
    dot: "bg-rose-500",
  },
};

export const QUOTA_TYPE_LABEL: Record<string, string> = {
  window_limit: "5 小时窗口限额",
  daily_limit: "每日调用限额",
  token_billing: "月度费用预算",
};

export function levelColor(level: string): {
  bar: string;
  text: string;
  ring: string;
} {
  if (level === "exceeded") {
    return { bar: "bg-rose-500", text: "text-rose-600", ring: "ring-rose-200" };
  }
  if (level === "warn") {
    return {
      bar: "bg-amber-500",
      text: "text-amber-600",
      ring: "ring-amber-200",
    };
  }
  return {
    bar: "bg-indigo-500",
    text: "text-indigo-600",
    ring: "ring-indigo-200",
  };
}
