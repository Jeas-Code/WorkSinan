import type { GoalSuggestion } from "../../lib/types";

export type Pick = { owner?: string; reviewer?: string };
export function assignStages(plan: GoalSuggestion, owner: string | undefined, picks: Record<string, Pick>) {
  return plan.stages.map((m) => {
    const choice = picks[m.title.split(" · ")[0]];
    const assigned = choice?.owner && plan.eligible.includes(choice.owner)
      ? choice.owner : m.ownerEmployeeId === plan.ownerEmployeeId ? owner : m.ownerEmployeeId;
    const reviewer = [choice?.reviewer, m.reviewerEmployeeId, ...plan.reviewers]
      .find((id) => id && id !== assigned && plan.reviewers.includes(id));
    return { ...m, ownerEmployeeId: assigned, reviewerEmployeeId: reviewer ?? null };
  });
}
