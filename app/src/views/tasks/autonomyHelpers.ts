import type { PlaybookInputVar, PlaybookStep, TaskItem } from "../../lib/types";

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
  checklistText?: string;
  antiPatternsText?: string;
}

/** 将多行文本拆分为清洗后的条目列表（自动剥离常见列表前缀） */
export function parsePlaybookLines(text?: string | null): string[] {
  if (!text) return [];
  return text
    .split(/\r?\n/)
    .map((line) => line.trim().replace(/^[-*•]\s+/, "").trim())
    .filter(Boolean);
}

/** 规范化并按 key 去重自定义 Playbook 输入变量 */
export function normalizePlaybookInputVars(vars: PlaybookInputVar[]): PlaybookInputVar[] {
  const seen = new Set<string>();
  const out: PlaybookInputVar[] = [];
  for (const item of vars) {
    const key = item.key.trim().replace(/[^a-zA-Z0-9_]/g, "");
    if (!key || seen.has(key)) continue;
    seen.add(key);
    const label = item.label.trim() || key;
    const defaultValue = item.defaultValue?.trim() || null;
    out.push({
      key,
      label,
      defaultValue,
      required: Boolean(item.required),
    });
  }
  return out;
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
    .map((s) => {
      const checklist = parsePlaybookLines(s.checklistText);
      const antiPatterns = parsePlaybookLines(s.antiPatternsText);
      return {
        title: s.title.trim(),
        role: s.role.trim(),
        promptTemplate: s.promptTemplate.trim(),
        autoApprove: s.autoApprove,
        verifyCmd: s.verifyCmd.trim() || null,
        assignedTool: s.assignedTool || null,
        employeeId: s.employeeId || null,
        ...(checklist.length > 0 ? { checklist } : {}),
        ...(antiPatterns.length > 0 ? { antiPatterns } : {}),
      };
    });
}

export type PipelineOverallStatus = "failed" | "running" | "waiting_review" | "done" | "todo";

export interface PipelineBatch {
  key: string;
  title: string;
  tasks: TaskItem[];
  doneCount: number;
  runningCount: number;
  waitingReviewCount: number;
  failedCount: number;
  total: number;
  progressPercent: number;
  overallStatus: PipelineOverallStatus;
  latestUpdatedAt: string;
}

/** 提取流水线批次的干净主题名：去掉 `[1/3 定位] ` 或 `[日报 2026-12-06] ` 等阶段前缀 */
export function extractPipelineTopic(title: string): string {
  const cleaned = title.replace(/^\[[^\]]+\]\s*/, "").trim();
  return cleaned || title.trim() || "未命名流水线";
}

/** 统计每个任务有多少个下游任务直接依赖它 */
export function countDownstreamDependents(
  tasks: Array<Pick<TaskItem, "id" | "dependsOn">>,
): Map<string, number> {
  const counts = new Map<string, number>();
  for (const task of tasks) {
    for (const depId of task.dependsOn ?? []) {
      counts.set(depId, (counts.get(depId) ?? 0) + 1);
    }
  }
  return counts;
}

/**
 * 将已加载任务按 `dependsOn` 连通分量自动聚合为流水线批次（≥2 个串联任务），
 * 每个批次内部按拓扑顺序（上游 → 下游）排列，独立任务归入 `standalone`。
 */
export function buildPipelineBatches(tasks: TaskItem[]): {
  batches: PipelineBatch[];
  standalone: TaskItem[];
} {
  if (tasks.length === 0) return { batches: [], standalone: [] };
  const byId = new Map<string, TaskItem>();
  const adjacency = new Map<string, Set<string>>();
  for (const t of tasks) {
    byId.set(t.id, t);
    adjacency.set(t.id, new Set());
  }
  for (const t of tasks) {
    for (const depId of t.dependsOn ?? []) {
      if (!byId.has(depId)) continue;
      adjacency.get(t.id)?.add(depId);
      adjacency.get(depId)?.add(t.id);
    }
  }

  const visited = new Set<string>();
  const batches: PipelineBatch[] = [];
  const standalone: TaskItem[] = [];

  for (const task of tasks) {
    if (visited.has(task.id)) continue;
    const compIds: string[] = [];
    const queue: string[] = [task.id];
    visited.add(task.id);
    while (queue.length > 0) {
      const curr = queue.shift()!;
      compIds.push(curr);
      for (const next of adjacency.get(curr) ?? []) {
        if (!visited.has(next)) {
          visited.add(next);
          queue.push(next);
        }
      }
    }

    if (compIds.length < 2) {
      standalone.push(task);
      continue;
    }

    // 批次内拓扑排序（Kahn 算法）：上游先、下游后，同层按创建时间升序
    const compSet = new Set(compIds);
    const inDegree = new Map<string, number>();
    const children = new Map<string, string[]>();
    for (const id of compIds) {
      inDegree.set(id, 0);
      children.set(id, []);
    }
    for (const id of compIds) {
      const item = byId.get(id)!;
      for (const depId of item.dependsOn ?? []) {
        if (compSet.has(depId)) {
          inDegree.set(id, (inDegree.get(id) ?? 0) + 1);
          children.get(depId)?.push(id);
        }
      }
    }

    const ready = compIds
      .filter((id) => (inDegree.get(id) ?? 0) === 0)
      .sort((a, b) => (byId.get(a)!.createdAt || "").localeCompare(byId.get(b)!.createdAt || ""));
    const ordered: TaskItem[] = [];
    while (ready.length > 0) {
      const curr = ready.shift()!;
      ordered.push(byId.get(curr)!);
      for (const child of children.get(curr) ?? []) {
        const nextDeg = (inDegree.get(child) ?? 1) - 1;
        inDegree.set(child, nextDeg);
        if (nextDeg === 0) {
          ready.push(child);
          ready.sort((a, b) =>
            (byId.get(a)!.createdAt || "").localeCompare(byId.get(b)!.createdAt || ""),
          );
        }
      }
    }
    // 兜底：若历史脏数据存在环路，补齐未入队节点
    if (ordered.length < compIds.length) {
      const seenOrdered = new Set(ordered.map((t) => t.id));
      for (const id of compIds) {
        if (!seenOrdered.has(id)) ordered.push(byId.get(id)!);
      }
    }

    const doneCount = ordered.filter((t) => t.status === "done").length;
    const runningCount = ordered.filter((t) => t.status === "running").length;
    const waitingReviewCount = ordered.filter((t) => t.status === "waiting_review").length;
    const failedCount = ordered.filter((t) => t.status === "failed").length;
    const total = ordered.length;
    const progressPercent = Math.round((doneCount / total) * 100);
    const overallStatus: PipelineOverallStatus =
      failedCount > 0
        ? "failed"
        : runningCount > 0
          ? "running"
          : waitingReviewCount > 0
            ? "waiting_review"
            : doneCount === total
              ? "done"
              : "todo";
    const latestUpdatedAt = ordered.reduce(
      (max, t) => ((t.updatedAt || "") > max ? t.updatedAt || "" : max),
      "",
    );

    batches.push({
      key: `pipeline-${ordered[0].id}`,
      title: extractPipelineTopic(ordered[0].title),
      tasks: ordered,
      doneCount,
      runningCount,
      waitingReviewCount,
      failedCount,
      total,
      progressPercent,
      overallStatus,
      latestUpdatedAt,
    });
  }

  batches.sort((a, b) => b.latestUpdatedAt.localeCompare(a.latestUpdatedAt));
  return { batches, standalone };
}
