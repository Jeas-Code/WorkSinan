import type { Goal } from "../../lib/types";

export interface GoalOverviewStats {
  total: number;
  activeCount: number;
  paused: number;
  completed: number;
  awaitingApproval: number;
  budgetedCount: number;
  legacyCount: number;
  totalBudgetTokens: number;
  totalUsedTokens: number;
  totalBudgetRatio: number | null;
  overBudgetCount: number;
  totalTurnsUsed: number;
  dailyTurnsUsed: number;
  dailyTokensUsed: number;
  nextHeartbeat: string | null;
}

export function summarizeGoalStats(goals: Goal[]): GoalOverviewStats {
  const visible = goals.filter((g) => g.status !== "archived");
  const active = visible.filter((g) => g.status === "active");
  const paused = visible.filter((g) => g.status === "paused").length;
  const completed = visible.filter((g) => g.status === "completed").length;
  const awaitingApproval = visible.filter(
    (g) => g.status !== "completed" && g.planningPhase === "awaiting_approval",
  ).length;

  const budgeted = active.filter((g) => g.totalTokenBudget != null);
  const legacy = active.filter((g) => g.totalTokenBudget == null);

  const totalBudgetTokens = budgeted.reduce((acc, g) => acc + (g.totalTokenBudget ?? 0), 0);
  const totalUsedTokens = budgeted.reduce((acc, g) => acc + (g.totalTokensUsed ?? 0), 0);
  const totalBudgetRatio =
    totalBudgetTokens > 0 ? Math.round((totalUsedTokens / totalBudgetTokens) * 100) : null;
  const overBudgetCount = budgeted.filter(
    (g) => (g.totalTokenBudget ?? 0) > 0 && (g.totalTokensUsed ?? 0) >= (g.totalTokenBudget ?? 0),
  ).length;
  const totalTurnsUsed = budgeted.reduce((acc, g) => acc + (g.totalTurnsUsed ?? 0), 0);

  const dailyTurnsUsed = legacy.reduce((acc, g) => acc + g.turnsUsedToday, 0);
  const dailyTokensUsed = legacy.reduce((acc, g) => acc + (g.tokensUsedToday ?? 0), 0);

  const nextHeartbeat =
    active
      .map((g) => g.nextHeartbeatAt)
      .filter((v): v is string => Boolean(v))
      .sort()[0] ?? null;

  return {
    total: visible.length,
    activeCount: active.length,
    paused,
    completed,
    awaitingApproval,
    budgetedCount: budgeted.length,
    legacyCount: legacy.length,
    totalBudgetTokens,
    totalUsedTokens,
    totalBudgetRatio,
    overBudgetCount,
    totalTurnsUsed,
    dailyTurnsUsed,
    dailyTokensUsed,
    nextHeartbeat,
  };
}
