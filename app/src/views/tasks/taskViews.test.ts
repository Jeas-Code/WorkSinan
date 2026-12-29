import { describe, expect, it } from "vitest";
import type { TaskItem } from "../../lib/types";
import { blockedReason, byDate, canReview, lane, loadSnapshot, monthGrid } from "./taskViewHelpers";

function task(id: string, changes: Partial<TaskItem> = {}): TaskItem {
  return { id, status: "todo", title: id, description: "", tags: [], autoRun: false,
    contextDocIds: [], attachments: [], progress: 0, createdAt: "2026-01-01", updatedAt: "", ...changes };
}

describe("跨页任务视图", () => {
  it("按每页 500 条读取全部任务", async () => {
    const tasks = Array.from({length: 600}, (_,i) => task(String(i)));
    const rows = await loadSnapshot(async offset => ({ items: tasks.slice(offset, offset + 500), total: tasks.length }));
    expect(rows).toHaveLength(600);
    expect(rows.at(-1)?.id).toBe("599");
  });
  it("跨页记录发生漂移时阻止执行", async () => {
    await expect(loadSnapshot(async () => ({ items: [task("1")], total: 2 }))).rejects.toThrow("排序");
    await expect(loadSnapshot(async offset => ({ items: [task("1")], total: offset ? 3 : 2 }))).rejects.toThrow("数量");
  });
  it("日历以周一开始，闰月包含 29 日，未排期不取创建日", () => {
    const dates = monthGrid(new Date(2024, 1, 2));
    expect(dates[3]).toBe("2024-02-01");
    expect(dates).toContain("2024-02-29");
    expect(dates).toHaveLength(35);
    const list = byDate([task("n"), task("s", {scheduledAt:"2024-02-29"})]);
    expect(list.get("未排期")?.map(t => t.id)).toEqual(["n"]);
    expect(list.get("2024-02-29")?.map(t => t.id)).toEqual(["s"]);
  });
  it("澄清不可拖动审核", () => {
    const pending = task("1", {status: "waiting_review", clarificationQuestion: "如何处理？"});
    expect(lane(pending)).toBe("待回复");
    expect(canReview(pending)).toBe(false);
    expect(canReview({...pending, clarificationQuestion:null})).toBe(true);
  });
  it("批量编辑保持原有标签并排除重复项，执行中仍可只读导出", () => {
    const item = task("x", { tags: ["原标签"], employeeId: "e1" });
    expect(blockedReason(item, "addTag", false, "#原标签")).toBeTruthy();
    expect(blockedReason(item, "removeTag", false, "#原标签")).toBe("");
    expect(blockedReason(item, "addTag", false, "新标签")).toBe("");
    expect(blockedReason(item, "employee", false, "e1")).toBeTruthy();
    expect(blockedReason({...item, goalId:"g"}, "employee", false, "e2")).toBeTruthy();
    expect(blockedReason({...item, status:"running"}, "employee", false, "e2")).toBeTruthy();
    expect(blockedReason({...item, status:"running"}, "export", true)).toBe("");
    expect(item.tags).toEqual(["原标签"]);
  });
  it("已归档、受阻、非目标状态的任务不参与批量执行", () => {
    const ready = task("1", {assignedTool: "local"});
    expect(blockedReason(ready, "dispatch", false)).toBe("");
    expect(blockedReason(ready, "retry", false)).toBeTruthy();
    expect(blockedReason(ready, "dispatch", true)).toBeTruthy();
    expect(blockedReason({...ready, blocked:"待归属"}, "dispatch", false)).toBe("待归属");
    expect(blockedReason({...ready, goalId: "g"}, "move", false)).toBeTruthy();
    expect(blockedReason({...ready, status:"done"}, "archive", false)).toBe("");
  });
});
