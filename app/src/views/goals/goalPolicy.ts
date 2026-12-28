import type { Goal } from "../../lib/types";

type Budget = Pick<Goal, "dailyTokenBudget" | "tokensUsedToday" | "totalTokenBudget" | "totalTokensUsed">;

export function goalBudget(goal: Budget) {
  const total = goal.totalTokenBudget != null;
  const limit = goal.totalTokenBudget ?? goal.dailyTokenBudget ?? 0;
  const used = (total ? goal.totalTokensUsed : goal.tokensUsedToday) ?? 0;
  const exhausted = limit > 0 && used >= limit;
  const percent = limit > 0 ? Math.round(100 * used / limit) : null;
  return { total, used, limit, exhausted, percent };
}

type StandupGoal = Budget & Pick<Goal, "status" | "planningPhase">
  & Partial<Pick<Goal, "turnsUsedToday" | "dailyTurnBudget">>;

export function canHoldStandup(goal: StandupGoal) {
  const { total, exhausted } = goalBudget(goal);
  const outOfTurns = !total && goal.dailyTurnBudget != null
    && (goal.turnsUsedToday ?? 0) >= goal.dailyTurnBudget;
  return goal.status === "active" && goal.planningPhase !== "awaiting_approval"
    && goal.planningPhase !== "completed" && !exhausted && !outOfTurns;
}

export const standupHint = "让牵头人现在召集团队，在群聊中核对进展、处理阻塞并安排下一步。会消耗 Token。";
