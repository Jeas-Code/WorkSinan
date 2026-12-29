import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WorkspaceData } from "./model";
import Workbench from "./Workbench";

const data: WorkspaceData = {
  goals: [],
  employees: [],
  projects: [{ id: "project", name: "财务报表", archived: false, workDir: null, mode: "smart" }],
  overview: {
    decisions: [], today: 0, running: 0, conflicts: 0,
    items: [{
      id: "task", projectId: "project", topicId: null, sourceGroupId: null, goalId: null,
      title: "核对本月收入", question: "跨月退款按哪天记账？", status: "waiting_review",
      employeeId: null, tags: [], blocked: null, source: null, workDir: null,
      mode: "smart", updatedAt: "2026-01-05", completedAt: null,
    }],
  },
};

function render(snapshot = data) {
  vi.stubGlobal("React", React);
  return renderToStaticMarkup(
    <Workbench {...snapshot} root="sample" open={vi.fn()} refresh={vi.fn()} notify={vi.fn()} />,
  );
}

describe("双模式工作台", () => {
  beforeEach(() => { vi.stubGlobal("localStorage", { getItem: () => null }); });
  afterEach(() => vi.unstubAllGlobals());

  it("首次打开显示待回答的原始问题", () => {
    const page = render();
    expect(page).toContain("跨月退款按哪天记账？");
    expect(page).toContain("待回复");
    expect(page).toContain("今日交付");
  });

  it("恢复经营总览并保留相同的待办", () => {
    vi.stubGlobal("localStorage", { getItem: (key: string) => key === "worksinan.home.sample" ? "overview" : null });
    const page = render();
    expect(page).toContain("财务报表");
    expect(page).toContain("活跃项目");
    expect(page).toContain("跨月退款按哪天记账？");
  });

  it("事项处理完成后，空列表不会继续显示旧问题", () => {
    const page = render({ ...data, overview: { ...data.overview, items: [] } });
    expect(page).toContain("目前没有需要你处理的事项");
    expect(page).not.toContain("跨月退款按哪天记账？");
  });
});
