import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { assignStages } from "./assignStages";
import { BudgetEstimate } from "./NewGoalModal";
import type { GoalSuggestion } from "../../lib/types";
vi.mock("../../lib/api", () => ({ api: {} }));

const plan: GoalSuggestion = {
  groupId: "g", ownerEmployeeId: "lead", eligible: ["lead", "writer", "review"],
  reviewers: ["review"], signals: ["多部分交付", "专业判断"],
  samples: 4, tokensPerCall: 203116, calls: 13, totalTokenBudget: 3170000,
  stages: [
    { title: "资料 · 指南", ownerEmployeeId: "writer", reviewerEmployeeId: "review" },
    { title: "交付 · 指南", ownerEmployeeId: "lead", reviewerEmployeeId: "review" },
  ],
};

describe("长期目标新建草案", () => {
  it("显示估算依据、预留与本地样本，样本不足时说明回退", () => {
    const render = (samples: number) => renderToStaticMarkup(createElement(BudgetEstimate, { plan: { ...plan, samples } }));
    const html = render(4);
    for (const text of ["3,170,000", "专业判断", "13 次", "203,116", "20%", "4 笔"]) expect(html).toContain(text);
    expect(render(0)).toContain("默认估值");
    expect(html).not.toContain("每日");
  });
  it("允许改派，跳过原群失效人选，不得自审", () => {
    const changed = assignStages(plan, "writer", { "资料": { owner: "other" }, "交付": { owner: "lead" } });
    expect(changed.map(s => s.ownerEmployeeId)).toEqual(["writer", "lead"]);
    const conflict = assignStages(plan, "review", {});
    expect(conflict[1].reviewerEmployeeId).toBeNull();
    expect(conflict[0].reviewerEmployeeId).toEqual("review");
  });
});
