import type { DigitalEmployee, Goal } from "../../lib/types";
import type { Project, WorkItem } from "../../lib/projects";

export function workload(tasks: WorkItem[], project = "") {
  const result = new Map<string, { running: number; waiting: number; todo: number; done: number; failed: number }>();
  for (const task of tasks) {
    if (task.blocked === "cancelled" || (project && task.projectId !== project)) continue;
    const key = task.employeeId ?? "";
    const row = result.get(key) ?? { running: 0, waiting: 0, todo: 0, done: 0, failed: 0 };
    switch (task.status) {
      case "running": row.running++; break;
      case "waiting_review": row.waiting++; break;
      case "todo": row.todo++; break;
      case "done": row.done++; break;
      case "failed": row.failed++; break;
    }
    result.set(key, row);
  }
  return result;
}

type Match = { project: Project; reasons: string[] };
export function matchingProjects(projects: Project[], goals: Goal[]) {
  const active = projects.filter(p => !p.archived);
  const byGoal = new Map(goals.map(g => [g.id, g]));
  const members = new Map<string, Set<string>>();
  for (const goal of goals) {
    if (!goal.projectId || goal.status === "archived") continue;
    const known = members.get(goal.groupId) ?? new Set<string>();
    known.add(goal.projectId);
    members.set(goal.groupId, known);
  }
  const path = (v: string) => v.replace(/\\/g, "/").replace(/\/+$/, "");
  return (task: WorkItem): Match[] => {
    const goal = task.goalId ? byGoal.get(task.goalId) : undefined;
    return active.flatMap(project => {
      const reasons: string[] = [];
      if (task.workDir && project.workDir && path(task.workDir) === path(project.workDir)) reasons.push("相同工作目录");
      const key = project.name.toLowerCase();
      if (project.name.length > 1 && task.title.toLowerCase().includes(key)) reasons.push("标题");
      if (task.tags?.some(t => t.toLowerCase() === key)) reasons.push("标签");
      if (goal?.projectId === project.id) reasons.push("关联目标");
      if (task.sourceGroupId && members.get(task.sourceGroupId)?.has(project.id)) reasons.push("来源群曾关联项目");
      return reasons.length ? [{ project, reasons }] : [];
    });
  };
}

// A bounded comparison prevents a large imported document from allocating an N × M matrix.
export function compareLines(fixed: string, source: string, limit = 160) {
  const original = fixed.replace(/\r\n/g, "\n").split("\n");
  const current = source.replace(/\r\n/g, "\n").split("\n");
  let start = 0;
  while (start < Math.min(original.length, current.length) && original[start] === current[start]) start++;
  let end = 0;
  while (end < Math.min(original.length, current.length) - start &&
    original[original.length - end - 1] === current[current.length - end - 1]) end++;
  const show = (lines: string[]) => lines.slice(start, Math.min(lines.length - end, start + limit)).join("\n").slice(0, 24000);
  const removed = original.length - start - end, added = current.length - start - end;
  return {
    start: start + 1, removed, added, oldText: show(original), newText: show(current),
    clipped: Math.max(removed, added) > limit || show(original).length >= 24000 || show(current).length >= 24000
  };
}

// This is a UI hint only. Execution always checks the current role and permissions server-side.
export function reviewerHint(e: DigitalEmployee) {
  if (!e.enabled) return "员工已停用";
  if (e.permissionLevel === "readonly") return "只读岗位不能执行阶段复核";
  if (e.profile?.pending) return "请先确认岗位分工";
  if (e.runtimeMode !== "cloud_llm" && !e.toolKey?.trim()) return "复核前需要绑定工具";
  const roles = /审查|测试|验收|质检|质量|复核|qa|review|audit|tester/i;
  const rules = e.allowedMcpTools.map(s => s.trim());
  if (!roles.test(e.role + " " + e.name) && !rules.some(rule => rule.toLowerCase() === "reject_and_requeue_task")) return "未配置复核资格";
  if (rules.length && !rules.some(rule => rule === "resolve_milestone_review" ||
    (rule.endsWith("*") && "resolve_milestone_review".startsWith(rule.slice(0, -1))))) return "白名单不含阶段复核工具";
  return "可作为独立复核候选，不能复核本人执行的阶段";
}
