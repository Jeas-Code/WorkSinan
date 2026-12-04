import { describe, expect, it } from "vitest";

/**
 * 这些用例复刻 TasksView 里的过滤与计数逻辑。
 * 之所以不直接渲染组件：TasksView 依赖 Tauri invoke，
 * 在单元测试环境下没有 window.__TAURI_INTERNALS__。
 * 逻辑一旦改动，请同步这里的期望值。
 */
type FilterKey = "all" | "todo" | "running" | "waiting_review" | "closed" | "failed";

/** 与后端 search_tasks 的 WHERE 子句保持一致：closed 只命中 done，failed 单独命中 */
function matchesFilter(status: string, filter: FilterKey): boolean {
  if (filter === "all") return true;
  if (filter === "closed") return status === "done";
  if (filter === "failed") return status === "failed";
  if (filter === "todo") return status === "todo";
  return status === filter;
}

function countByFilter(statuses: string[]): Record<FilterKey, number> {
  const result: Record<FilterKey, number> = {
    all: statuses.length,
    todo: 0,
    running: 0,
    waiting_review: 0,
    closed: 0,
    failed: 0,
  };
  for (const status of statuses) {
    if (status === "todo") result.todo += 1;
    else if (status === "running") result.running += 1;
    else if (status === "waiting_review") result.waiting_review += 1;
    else if (status === "failed") result.failed += 1;
    else result.closed += 1;
  }
  return result;
}

describe("任务过滤与计数", () => {
  const statuses = ["todo", "todo", "running", "waiting_review", "done", "failed"];

  it("失败单独计数，不并入已完成", () => {
    expect(countByFilter(statuses)).toEqual({
      all: 6,
      todo: 2,
      running: 1,
      waiting_review: 1,
      closed: 1,
      failed: 1,
    });
  });

  it("各状态计数之和等于全部，保证没有任务被藏起来", () => {
    const counts = countByFilter(statuses);
    expect(
      counts.todo + counts.running + counts.waiting_review + counts.closed + counts.failed,
    ).toBe(counts.all);
  });

  it("closed 只命中已完成，failed 只命中失败", () => {
    expect(statuses.filter((s) => matchesFilter(s, "closed"))).toEqual(["done"]);
    expect(statuses.filter((s) => matchesFilter(s, "failed"))).toEqual(["failed"]);
  });

  it("具体状态只看自身", () => {
    expect(statuses.filter((s) => matchesFilter(s, "running"))).toEqual(["running"]);
    expect(statuses.filter((s) => matchesFilter(s, "todo"))).toEqual(["todo", "todo"]);
    expect(statuses.filter((s) => matchesFilter(s, "all"))).toHaveLength(6);
  });
});

describe("分页追加去重", () => {
  it("追加时按 id 去重，避免刷新与翻页竞态产生重复行", () => {
    const append = (prev: { id: string }[], next: { id: string }[]) => {
      const seen = new Set(prev.map((item) => item.id));
      return [...prev, ...next.filter((item) => !seen.has(item.id))];
    };
    const first = [{ id: "a" }, { id: "b" }];
    const second = [{ id: "b" }, { id: "c" }];
    expect(append(first, second).map((i) => i.id)).toEqual(["a", "b", "c"]);
  });
});
