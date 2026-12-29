import { TASK_STATUS_META } from "../../lib/utils";
import type { TaskItem, TaskPage } from "../../lib/types";

export const lanes = ["待办", "执行中", "待回复", "待验收", "失败", "已完成"];

export function lane(task: TaskItem) {
  if (task.status === "waiting_review") return task.clarificationQuestion ? "待回复" : "待验收";
  return TASK_STATUS_META[task.status].label;
}

export function canReview(task: TaskItem) {
  return task.status === "waiting_review" && !task.clarificationQuestion && !task.blocked;
}

export function localDateKey(date: Date) {
  return [date.getFullYear(), String(date.getMonth() + 1).padStart(2, "0"), String(date.getDate()).padStart(2, "0")].join("-");
}

export function monthGrid(month: Date) {
  const first = new Date(month.getFullYear(), month.getMonth(), 1);
  const leading = (first.getDay() + 6) % 7;
  const days = new Date(month.getFullYear(), month.getMonth() + 1, 0).getDate();
  return Array.from({ length: Math.ceil((leading + days) / 7) * 7 }, (_, i) => {
    const n = i - leading + 1;
    return n < 1 || n > days ? null : localDateKey(new Date(month.getFullYear(), month.getMonth(), n));
  });
}

export function byDate(tasks: TaskItem[]) {
  const grouped = new Map<string, TaskItem[]>();
  for (const task of tasks) {
    const date = task.scheduledAt || "未排期";
    const list = grouped.get(date) ?? [];
    list.push(task);
    grouped.set(date, list);
  }
  return grouped;
}

// 先冻结一次读取的记录数。并发删除或新增造成跨页重复时，请求方须重新读取后再操作。
export async function loadSnapshot(
  read: (offset: number) => Promise<Pick<TaskPage, "items" | "total">>,
  cancelled: () => boolean = () => false,
) {
  const entries = new Map<string, TaskItem>();
  let total: number | undefined;
  let offset = 0;
  do {
    const page = await read(offset);
    if (cancelled()) return [];
    if (total === undefined) total = page.total;
    if (page.total !== total || (!page.items.length && total > offset)) {
      throw new Error("任务数量已变化，请刷新后重试");
    }
    for (const task of page.items) entries.set(task.id, task);
    offset += page.items.length;
  } while (offset < total);
  if (entries.size !== total) throw new Error("任务排序已变化，请刷新后重试");
  return Array.from(entries.values());
}

export type BatchKind = "dispatch" | "retry" | "move" | "archive" | "employee" | "addTag" | "removeTag" | "export";
export function blockedReason(task: TaskItem, action: BatchKind, projectArchived: boolean, value = "") {
  if (action === "export") return "";
  if (projectArchived) return "来源项目已归档";
  if (task.blocked === "cancelled") return "任务已取消";
  if (task.blocked === "pending_project") return "待确认项目归属";
  if (task.blocked) return task.blocked;
  if (action === "employee") {
    if (task.goalId || task.sourceGroupId) return "请从原目标或群聊调整分工";
    if (task.status !== "todo" && task.status !== "failed") return "仅可调整待办和失败任务";
    if (value && task.employeeId === value) return "已指派此员工";
    return "";
  }
  if (action === "addTag" || action === "removeTag") {
    if (task.status === "running") return "运行中";
    const name = value.trim().replace(/^#+/, "").trim();
    if (!name) return "请填写标签";
    if (action === "addTag" && task.tags.includes(name)) return "已包含此标签";
    if (action === "removeTag" && !task.tags.includes(name)) return "未包含此标签";
    return "";
  }
  if (action === "archive") return task.status === "done" ? "" : "尚未完成";
  if (action === "move") {
    if (task.goalId || task.sourceGroupId) return "请从原目标或群聊处理";
    return task.status === "running" ? "运行中" : "";
  }
  if (task.status !== (action === "dispatch" ? "todo" : "failed")) return "状态不适用";
  if (!task.assignedTool && !task.employeeId) return "未指派执行工具";
  return "";
}
