import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Goal, GoalDeliveries } from "../../lib/types";
import { GoalProgress } from "./GoalProgress";
import { GoalStateText } from "./GoalDeliveriesButton";
import { canHoldStandup } from "./goalPolicy";
import { deliveryFiles } from "./deliveryFiles";

vi.mock("../../lib/api", () => ({ api: {} }));

const goal = {
  status: "completed", planningPhase: "completed", milestoneCount: 3,
  completedMilestones: 3, taskCount: 9, doneTasks: 9, maxHops: 3,
  totalTokenBudget: 9_000_000, totalTokensUsed: 8_676_813, totalTurnsUsed: 6,
} as Goal;

describe("目标卡片", () => {
  it("分别展示结项、阶段工作单和实际预算占比", () => {
    const html = renderToStaticMarkup(<GoalProgress goal={goal} />);
    expect(html).toContain("目标完成度 100%");
    expect(html).toContain("阶段 3/3 · 工作单 9/9");
    expect(html).toContain("全程 Token 预算使用率 96%");
    expect(html).not.toContain("width:96%");
  });
  it("待终验时标注阶段完成度，未拆解时不伪造百分比", () => {
    const active = { ...goal, status: "active", planningPhase: "verifying" };
    expect(renderToStaticMarkup(<GoalProgress goal={active} />)).toContain("阶段完成度 100%");
    const legacy = { ...active, milestoneCount: 0, totalTokenBudget: null, dailyTokenBudget: 100, tokensUsedToday: 34 };
    const html = renderToStaticMarkup(<GoalProgress goal={legacy} />);
    expect(html).toContain("阶段完成度 待拆解");
    expect(html).toContain("今日 Token 预算使用率 34%");
  });
  it("不向已完成目标建议追加预算", () => {
    const html = renderToStaticMarkup(<GoalProgress goal={{...goal, totalTokensUsed: 9_100_000}} />);
    expect(html).toContain("预算使用率 101%");
    expect(html).not.toContain("重新审批");
  });
  it("仅允许符合条件的进行中目标发起站会", () => {
    const active = { status: "active", planningPhase: "executing" };
    expect(canHoldStandup(active)).toBe(true);
    for (const status of ["completed", "paused", "archived"]) {
      expect(canHoldStandup({ ...active, status })).toBe(false);
    }
    expect(canHoldStandup({ ...active, planningPhase: "awaiting_approval" })).toBe(false);
    expect(canHoldStandup({ ...active, totalTokenBudget: 2, totalTokensUsed: 2 })).toBe(false);
    expect(canHoldStandup({ ...active, dailyTokenBudget: 1, tokensUsedToday: 2 })).toBe(false);
    const capped = { ...active, dailyTurnBudget: 3, turnsUsedToday: 3 };
    expect(canHoldStandup(capped)).toBe(false);
    expect(canHoldStandup({ ...capped, turnsUsedToday: 2 })).toBe(true);
    expect(canHoldStandup({ ...capped, totalTokenBudget: 100 })).toBe(true);
  });
});

describe("交付文件", () => {
  const data = {
    milestones: [
      { id: "m", seq: 3, title: "交付", baselineArtifacts: [
        { path: "C:/out/指南.md" }, { path: "C:/gone/指南.md" },
      ] },
    ],
    tasks: [{ id: "t", milestoneId: "m", title: "修订", outputDir: "C:\\out",
      listing: {items: ["RESULT.md", "初稿.md", "指南.md"].map(name => ({ name, relPath: name }))} }],
    reportDir: "C:\\goals\\g", report: "# 汇总",
  } as unknown as GoalDeliveries;
  it("看板中的交付文件可点击，预览只匹配实际目录中的文件", () => {
    const currentState = "完成\n交付文件：C:\\out\\指南.md\n下一行";
    const html = renderToStaticMarkup(<GoalStateText goal={{...goal, currentState}} />);
    expect(html).toContain("交付文件 · 指南.md");
    expect(html).toContain("下一行");
    const files = deliveryFiles(data, currentState);
    expect(files[0]).toMatchObject({taskId: "t", relPath: "指南.md", stage: 3, group: "看板提及的文件"});
    expect(files.filter(f => f.name === "指南.md")).toHaveLength(2);
    expect(files.find(f => f.path === "C:/gone/指南.md")?.dir).toBeUndefined();
    expect(files.find(f => f.report)?.name).toBe("最终交付报告");
    expect(files.some(f => f.group === "工作单摘要")).toBe(true);
  });
  it("嵌套文件只打开实际所在目录，不采用看板中的同名路径", () => {
    const listing = { ...data.tasks[0].listing, items: [
      { ...data.tasks[0].listing.items[0], name: "指南.md", relPath: "报告/定稿/指南.md" },
    ] };
    const files = deliveryFiles({ ...data, tasks: [{ ...data.tasks[0], listing }] }, "交付文件：D:/其他/指南.md");
    expect(files.find(f => f.taskId === "t")).toMatchObject({
      dir: "C:/out/报告/定稿", relPath: "报告/定稿/指南.md",
    });
  });
  it("不根据正文中任意路径新增文件，截断时仍可打开工作单目录", () => {
    expect(deliveryFiles({ ...data, milestones: [], tasks: [], reportDir: null }, "交付文件 /outside.md")).toEqual([]);
    const task = { ...data.tasks[0], listing: { items: [], truncated: true, maxDepth: 3, maxFiles: 500 } };
    expect(deliveryFiles({...data, tasks: [task]}, "").some(f => f.folderOnly && f.dir === task.outputDir)).toBe(true);
  });
});
