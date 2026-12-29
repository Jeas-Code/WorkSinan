import type { AutonomyMode, Project, WorkspaceOverview, WorkItem } from "../../lib/projects";
import type { DigitalEmployee, Goal, ToastTone } from "../../lib/types";

export type Destination = "home" | "projects" | "deliveries" | "tasks" | "goals" | "chat" | "settings"
  | "board" | "monitor" | "employees" | "meetings" | "knowledge" | "review" | "create" | "drafts";

export type Open = (to: Destination, id?: string) => void;
export interface WorkspaceData {
  overview: WorkspaceOverview;
  projects: Project[];
  employees: DigitalEmployee[];
  goals: Goal[];
}
export interface ViewProps extends WorkspaceData {
  open: Open;
  notify: (message: string, tone?: ToastTone) => void;
  refresh: () => void;
}
export const modes: Record<AutonomyMode, string> = { conservative: "保守", smart: "智能", autonomous: "高度自治" };
export const stateNames: Record<string, string> = {
  running: "执行中", waiting_review: "待验收", todo: "待办", failed: "失败", done: "已完成", cancelled: "已取消",
};
export function stateLabel(t: WorkItem) {
  if (t.blocked === "cancelled") return "已取消";
  if (t.blocked === "pending_project") return "确认归属";
  if (t.question && t.status === "waiting_review") return "待回复";
  return stateNames[t.status] ?? t.status;
}
export function summarize(data: WorkspaceData) {
  const all = data.overview.items.filter(t => t.blocked !== "cancelled");
  const decisions = data.overview.decisions ?? [];
  const review = all.filter(t => t.status === "waiting_review");
  const pending = all.filter(t => t.blocked === "pending_project" && t.status !== "waiting_review");
  const activeGoals = data.goals.filter(g => g.status !== "completed" && g.status !== "archived");
  const approvals = activeGoals.filter(g => g.planningPhase === "awaiting_approval" || g.planningPhase === "verifying");
  const total = pending.length + review.length + approvals.length + decisions.length + data.overview.conflicts;
  return { pending, review, activeGoals, approvals, decisions, total };
}
export const cardNames = {
  actions: "需要我处理", live: "正在执行", delivery: "最近交付",
  portfolio: "项目进展", team: "员工负荷", issues: "风险提醒", objectives: "长期目标", usage: "执行与成本"
};
export type CardId = keyof typeof cardNames;
export type Mode = "personal" | "overview";
export interface Layout {
  order: CardId[];
  hidden: CardId[];
  density: "紧凑" | "标准" | "舒适";
}
export function defaults(mode: Mode): Layout {
  return {
    order: mode === "personal" ? ["actions", "live", "delivery", "issues"] : ["portfolio", "team", "objectives", "usage", "issues", "actions"],
    hidden: [], density: "标准"
  };
}
export function readLayout(raw: string | null, mode: Mode): Layout {
  const base = defaults(mode);
  if (!raw) return base;
  try {
    const input = JSON.parse(raw) as Layout;
    const safe = (ids: CardId[]) => Array.from(new Set(ids.filter(id => base.order.includes(id))));
    const order = safe([...input.order, ...base.order]);
    const hidden = safe(input.hidden);
    return {
      order, hidden: hidden.length < order.length ? hidden : [],
      density: ["紧凑", "标准", "舒适"].includes(input.density) ? input.density : "标准"
    };
  } catch { return base; }
}
export function moveCard(order: CardId[], from: number, to: number) {
  if (Math.min(from, to) < 0 || Math.max(from, to) >= order.length || from === to) return order;
  const next = order.slice();
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
}
export function loadSetting(key: string) {
  try { return localStorage.getItem(key); } catch { return null; }
}
export function saveSetting(key: string, value: string) {
  try { localStorage.setItem(key, value); return true; } catch { return false; }
}
