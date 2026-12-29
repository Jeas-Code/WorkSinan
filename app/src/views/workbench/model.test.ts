import { describe, expect, it } from "vitest";
import type { Project, WorkItem } from "../../lib/projects";
import type { Goal } from "../../lib/types";
import { defaults, moveCard, readLayout, stateLabel, summarize } from "./model";
import { compareLines, matchingProjects, workload } from "./planning";
import { matchingSections } from "./settings";

const item: WorkItem = {
  tags: [], goalId: null, sourceGroupId: null, topicId: null,
  id: "example", title: "月度报告", status: "waiting_review", projectId: null, employeeId: null,
  question: null, blocked: null, source: null, updatedAt: "2026-12-01", completedAt: null,
  workDir: "D:\\Reports", mode: "smart",
};
const project: Project = { id: "reports", name: "财务部", workDir: "D:/Reports/", mode: "smart", archived: false };

describe("工作台", () => {
  it("统计全部待处理项，排除已取消任务和已归档目标", () => {
    const result = summarize({
      overview: {
        today: 0, running: 0, conflicts: 201, decisions: [
          { id: "d1", goalId: "1", reason: "口径" }, { id: "d2", goalId: "1", reason: "汇率" }],
        items: [...Array.from({ length: 101 }, (_, i) => ({ ...item, id: String(i) })),
        { ...item, blocked: "cancelled" }, { ...item, status: "todo", blocked: "pending_project" }]
      },
      projects: [], employees: [], goals: [
        { id: "1", status: "active", planningPhase: "awaiting_approval" },
        { id: "2", status: "archived", planningPhase: "verifying" }
      ] as Goal[]
    });
    expect(result.total).toBe(306);
    expect(result.approvals.map(g => g.id)).toEqual(["1"]);
  });
  it("区分审批、待回复与取消", () => {
    expect(stateLabel(item)).toBe("待验收");
    expect(stateLabel({ ...item, question: "口径？" })).toBe("待回复");
    expect(stateLabel({ ...item, status: "failed", blocked: "cancelled" })).toBe("已取消");
  });
  it("为单一匹配生成建议，共用目录不自动判定归属", () => {
    expect(matchingProjects([project], [])(item)[0].project).toEqual(project);
    expect(matchingProjects([project, { ...project, id: "2", name: "数据部" }], [])(item)).toHaveLength(2);
    expect(matchingProjects([{ ...project, archived: true }], [])(item)).toHaveLength(0);
  });
  it("保存顺序时不修改原卡片，拒绝越界移动", () => {
    const keys = defaults("personal").order;
    expect(moveCard(keys, 0, 2)).toEqual(["live", "delivery", "actions", "issues"]);
    expect(moveCard(keys, 1, -1)).toBe(keys);
    expect(keys[0]).toBe("actions");
  });
  it("保留有效个性设置，清理旧卡片、未知密度和不可见布局", () => {
    expect(readLayout("bad", "overview")).toEqual(defaults("overview"));
    expect(readLayout(JSON.stringify({ order: ["live", "other", "live"], hidden: ["delivery"], density: "none" }), "personal"))
      .toEqual({ order: ["live", "actions", "delivery", "issues"], hidden: ["delivery"], density: "标准" });
    expect(readLayout(JSON.stringify({ order: [], hidden: defaults("overview").order }), "overview").hidden).toEqual([]);
  });
  it("定位设置项并且忽略大小写", () => {
    expect(matchingSections(" yaml ").map(x => x.id)).toEqual(["tools"]);
    expect(matchingSections("快捷键").map(x => x.id)).toEqual(["capture"]);
  });
});

describe("项目工作与授权", () => {
  it("目标、标签和目录归属冲突时同时列出依据", () => {
    const other = { ...project, id: "B", workDir: null, name: "运营部" };
    const goal = { id: "G", groupId: "chat", projectId: "B" } as Goal;
    const rows = matchingProjects([project, other], [goal])({ ...item, tags: ["运营部"], goalId: "G", sourceGroupId: "chat" });
    expect(rows[0].reasons).toEqual(["相同工作目录"]);
    expect(rows[1].reasons).toEqual(["标签", "关联目标", "来源群曾关联项目"]);
  });
  it("超长文档差异显示有限字符，保留真实行计数", () => {
    const delta = compareLines("a\nb", "a\n" + "中".repeat(90000) + "\n".repeat(100000) + "b");
    expect(delta.added).toBe(100000);
    expect(delta.removed).toBe(0);
    expect(delta.newText.length).toBeLessThanOrEqual(24000);
    expect(delta.clipped).toBe(true);
    expect(compareLines("a\r\nb", "a\nb").added).toBe(0);
  });
  it("按项目分开统计主责人的任务状态，取消不计入失败", () => {
    const tasks = [{ ...item, employeeId: "user", projectId: "A" }, { ...item, status: "failed", blocked: "cancelled" },
    { ...item, status: "done", employeeId: "user", projectId: "B" }];
    expect(workload(tasks, "A").get("user")).toMatchObject({ waiting: 1, done: 0 });
    expect(workload(tasks).get("user")).toMatchObject({ waiting: 1, done: 1 });
    expect(workload(tasks).has("")).toBe(false);
  });
});
