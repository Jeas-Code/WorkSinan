import { describe, expect, it } from "vitest";
import type { Goal } from "../../lib/types";
import { summarizeGoalStats } from "./goalStats";

function makeGoal(patch: Partial<Goal>): Goal {
  return {
    id: "g1",
    title: "测试目标",
    description: "",
    successCriteria: "",
    status: "active",
    groupId: "grp1",
    ownerEmployeeId: "emp1",
    scheduleKind: "daily",
    scheduleValue: "09:30",
    maxHops: 3,
    dailyTurnBudget: 10,
    turnsUsedToday: 0,
    turnsDate: "2026-12-27",
    currentState: "",
    createdAt: "2026-12-27 09:00:00",
    updatedAt: "2026-12-27 09:00:00",
    ...patch,
  };
}

describe("summarizeGoalStats", () => {
  it("汇总进行中全程预算目标的累计 Token、比例、超预算数与旧目标今日消耗", () => {
    const stats = summarizeGoalStats([
      makeGoal({
        id: "new-1",
        planningPhase: "executing",
        totalTokenBudget: 1_000_000,
        totalTokensUsed: 400_000,
        totalTurnsUsed: 5,
        nextHeartbeatAt: "2026-12-28 09:30:00",
      }),
      makeGoal({
        id: "new-over",
        planningPhase: "awaiting_approval",
        totalTokenBudget: 500_000,
        totalTokensUsed: 550_000,
        totalTurnsUsed: 7,
        nextHeartbeatAt: "2026-12-28 08:00:00",
      }),
      makeGoal({
        id: "legacy-1",
        planningPhase: "executing",
        totalTokenBudget: null,
        turnsUsedToday: 3,
        tokensUsedToday: 85_000,
      }),
      makeGoal({ id: "paused-1", status: "paused", totalTokenBudget: 999_999, totalTokensUsed: 999_999 }),
      makeGoal({ id: "done-1", status: "completed" }),
      makeGoal({ id: "archived-1", status: "archived" }),
    ]);

    expect(stats.total).toBe(5);
    expect(stats.activeCount).toBe(3);
    expect(stats.paused).toBe(1);
    expect(stats.completed).toBe(1);
    expect(stats.awaitingApproval).toBe(1);
    expect(stats.budgetedCount).toBe(2);
    expect(stats.legacyCount).toBe(1);
    expect(stats.totalBudgetTokens).toBe(1_500_000);
    expect(stats.totalUsedTokens).toBe(950_000);
    expect(stats.totalBudgetRatio).toBe(63);
    expect(stats.overBudgetCount).toBe(1);
    expect(stats.totalTurnsUsed).toBe(12);
    expect(stats.dailyTurnsUsed).toBe(3);
    expect(stats.dailyTokensUsed).toBe(85_000);
    expect(stats.nextHeartbeat).toBe("2026-12-28 08:00:00");
  });

  it("纯旧目标模式下保留日消耗口径", () => {
    const stats = summarizeGoalStats([
      makeGoal({ id: "legacy-a", totalTokenBudget: null, turnsUsedToday: 2, tokensUsedToday: 40_000 }),
      makeGoal({ id: "legacy-b", totalTokenBudget: undefined, turnsUsedToday: 4, tokensUsedToday: 60_000 }),
    ]);

    expect(stats.budgetedCount).toBe(0);
    expect(stats.legacyCount).toBe(2);
    expect(stats.totalBudgetRatio).toBeNull();
    expect(stats.dailyTurnsUsed).toBe(6);
    expect(stats.dailyTokensUsed).toBe(100_000);
  });
});
