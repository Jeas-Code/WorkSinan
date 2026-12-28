import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { GoalBoardDetail } from "../../lib/types";
import { GoalOversightPanel } from "./GoalOversightPanel";
vi.mock("../../lib/api", () => ({ api: {} }));
function render(phase: string) {
  const detail = {
    goal: { status: "active", planningPhase: phase },
    milestones: [{ id: "one", title: "验收" }],
    tasks: [],
    oversight: {
      version: 1, assignments: [],
      decisions: [{ id: "d", reason: "缺少授权" }],
      assessments: [
        { id: "a", rule: { milestoneId: "one", title: "线索", kind: "metric", filename: "metric.json", startDay: "2026-12-27", endDay: "2026-12-31", target: 130, unit: "条" }, status: "missed", actual: 0, verified: 0, expected: 1, late: 0, files: [] },
        { id: "b", rule: { milestoneId: "one", title: "日报", kind: "operation", filename: "daily.md", startDay: "2026-12-27", endDay: null }, status: "operating", verified: 1, expected: 1, late: 0, files: [{ path: "/tmp/daily.md", current: true, day: "2026-12-27" }] },
      ],
    },
  } as unknown as GoalBoardDetail;
  return renderToStaticMarkup(createElement(GoalOversightPanel, {detail, employees: [], refresh: vi.fn(), notify: vi.fn()}));
}
describe("长期目标验收与决策", () => {
  it("区分未达标和运营中，保留零值，执行中不可增删改要求", () => {
    const html = render("executing");
    for (const text of ["指标未达标", "期末值 0", "持续运营中", "缺少授权"]) expect(html).toContain(text);
    expect(html).not.toContain("添加验收项");
    expect(html).not.toContain("编辑验收项");
    expect(html).not.toContain("删除验收项");

    const draftHtml = render("awaiting_approval");
    expect(draftHtml).toContain("添加验收项");
    expect(draftHtml).toContain("编辑验收项");
    // 无历史证据的验收项 a 允许删除，已有证据文件的验收项 b 不展示删除按钮
    expect(draftHtml.match(/删除验收项/g)?.length).toBe(1);
  });
});
