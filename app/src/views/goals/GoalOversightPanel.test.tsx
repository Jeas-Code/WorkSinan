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
        { id: "a", rule: { title: "线索", kind: "metric", target: 130 }, status: "missed", actual: 0, files: [] },
        { id: "b", rule: { title: "日报", kind: "operation" }, status: "operating", files: [] },
      ],
    },
  } as unknown as GoalBoardDetail;
  return renderToStaticMarkup(createElement(GoalOversightPanel, {detail, employees: [], refresh: vi.fn(), notify: vi.fn()}));
}
describe("长期目标验收与决策", () => {
  it("区分未达标和运营中，保留零值，执行中不可添加要求", () => {
    const html = render("executing");
    for (const text of ["指标未达标", "期末值 0", "持续运营中", "缺少授权"]) expect(html).toContain(text);
    expect(html).not.toContain("添加验收项");
    expect(render("awaiting_approval")).toContain("添加验收项");
  });
});
