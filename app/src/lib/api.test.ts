import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}));

import { api } from "./api";
import { DEFAULT_APPEARANCE } from "./theme";

describe("api 外观同步命令参数契约", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue(DEFAULT_APPEARANCE);
  });

  it("syncAppAppearance 必须以 appearance 为键传参（与 Rust 命令形参名一致）", async () => {
    await api.syncAppAppearance(DEFAULT_APPEARANCE);
    expect(invoke).toHaveBeenCalledWith("sync_app_appearance", {
      appearance: DEFAULT_APPEARANCE,
    });
    // 回归防护：曾误传 config 键导致 Tauri 参数解析失败、外观从未落盘
    expect(invoke.mock.calls[0][1]).not.toHaveProperty("config");
  });

  it("getAppAppearance 读取后端持久化的外观配置", async () => {
    await api.getAppAppearance();
    expect(invoke).toHaveBeenCalledWith("get_app_appearance");
  });
});
describe("目标审批与证据参数", () => {
  it("审批携带用户实际核对的版本，回复仅作用于对应决策", async () => {
    await api.approveGoalPlan("g", "revision", true);
    expect(invoke).toHaveBeenLastCalledWith("approve_goal_plan", {
      id: "g", draftVersion: "revision", startNow: true,
    });
    await api.resolveGoalDecision("g", "q", "继续");
    expect(invoke).toHaveBeenLastCalledWith("resolve_goal_decision", {
      id: "g", decisionId: "q", answer: "继续",
    });
    const rule = {
      milestoneId: "m1",
      kind: "delivery" as const,
      title: "方案文档",
      filename: "plan.md",
      startDay: "2026-12-27",
      endDay: null,
      target: null,
      unit: null,
    };
    await api.updateGoalObjective("g", "o1", rule);
    expect(invoke).toHaveBeenLastCalledWith("update_goal_objective", {
      id: "g", objectiveId: "o1", rule,
    });
    await api.deleteGoalObjective("g", "o1");
    expect(invoke).toHaveBeenLastCalledWith("delete_goal_objective", {
      id: "g", objectiveId: "o1",
    });
  });
});
