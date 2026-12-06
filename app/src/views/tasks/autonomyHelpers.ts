import type { PlaybookStep, TaskItem } from "../../lib/types";

export interface DependencySummary {
  state: "none" | "ready" | "waiting" | "blocked_failed";
  total: number;
  doneCount: number;
  failedTitles: string[];
  waitingTitles: string[];
}

/** 汇总任务的前置依赖完成情况，区分“前置失败阻塞 / 等待前置 / 已就绪” */
export function summarizeDependencies(
  task: Pick<TaskItem, "dependsOn">,
  taskMap: Map<string, Pick<TaskItem, "id" | "title" | "status">>,
): DependencySummary {
  const deps = task.dependsOn ?? [];
  if (deps.length === 0) {
    return {
      state: "none",
      total: 0,
      doneCount: 0,
      failedTitles: [],
      waitingTitles: [],
    };
  }
  let doneCount = 0;
  const failedTitles: string[] = [];
  const waitingTitles: string[] = [];

  for (const depId of deps) {
    const dep = taskMap.get(depId);
    if (!dep) {
      waitingTitles.push(depId.slice(0, 8));
    } else if (dep.status === "done") {
      doneCount += 1;
    } else if (dep.status === "failed") {
      failedTitles.push(dep.title);
    } else {
      waitingTitles.push(dep.title);
    }
  }

  const state =
    failedTitles.length > 0
      ? "blocked_failed"
      : waitingTitles.length > 0
        ? "waiting"
        : "ready";

  return {
    state,
    total: deps.length,
    doneCount,
    failedTitles,
    waitingTitles,
  };
}

export interface DraftPlaybookStep {
  title: string;
  role: string;
  promptTemplate: string;
  autoApprove: boolean;
  verifyCmd: string;
  assignedTool: string;
  employeeId: string;
}

/** 按偏移量移动流水线子步骤（越界时返回原数组） */
export function reorderPlaybookSteps<T>(steps: T[], index: number, delta: -1 | 1): T[] {
  const nextIndex = index + delta;
  if (index < 0 || index >= steps.length || nextIndex < 0 || nextIndex >= steps.length) {
    return steps;
  }
  const copy = [...steps];
  const [moved] = copy.splice(index, 1);
  copy.splice(nextIndex, 0, moved);
  return copy;
}

/** 过滤并规范化待保存的自定义流水线子步骤 */
export function normalizePlaybookDraftSteps(steps: DraftPlaybookStep[]): PlaybookStep[] {
  return steps
    .filter((s) => s.title.trim().length > 0)
    .map((s) => ({
      title: s.title.trim(),
      role: s.role.trim(),
      promptTemplate: s.promptTemplate.trim(),
      autoApprove: s.autoApprove,
      verifyCmd: s.verifyCmd.trim() || null,
      assignedTool: s.assignedTool || null,
      employeeId: s.employeeId || null,
    }));
}
