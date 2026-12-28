import type { Goal } from "../../lib/types";
import { cn } from "../../lib/utils";
import { goalBudget } from "./goalPolicy";

export function GoalProgress({ goal }: { goal: Goal }) {
  const { total, used, limit, percent, exhausted } = goalBudget(goal);
  const closed = goal.status === "completed";
  const stages = goal.milestoneCount ?? 0;
  const completed = goal.completedMilestones ?? 0;
  const progress = closed ? 100 : stages ? Math.floor(100 * completed / stages) : null;
  const remaining = limit - used;
  return (
    <section className="mt-3 space-y-2 rounded-xl bg-slate-50 px-3 py-2.5 text-[11px] text-slate-600">
      <div className="flex flex-wrap items-center justify-between gap-1">
        <strong className={cn("text-xs", closed ? "text-emerald-700" : "text-indigo-700")}>
          {closed ? "目标完成度" : "阶段完成度"} {progress == null ? "待拆解" : progress + "%"}
        </strong>
        <span>
          {stages > 0 && `阶段 ${completed}/${stages} · `}
          工作单 {goal.doneTasks ?? 0}/{goal.taskCount ?? 0}
        </span>
      </div>
      {progress != null && (
        <div className="h-1.5 overflow-hidden rounded-full bg-slate-200">
          <div className={cn("h-full rounded-full", closed ? "bg-emerald-500" : "bg-indigo-500")}
            style={{ width: `${progress}%` }} />
        </div>
      )}
      <div className="flex flex-wrap justify-between gap-1">
        <span>{total ? `累计协作 ${goal.totalTurnsUsed ?? 0} 轮` : `今日协作 ${goal.turnsUsedToday}/${goal.dailyTurnBudget} 轮`}</span>
        <span>单轮最多 {goal.maxHops} 跳接力</span>
      </div>
      {(limit > 0 || used > 0) && (
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-t border-slate-200/70 pt-2">
          <span className={cn("font-medium", !closed && exhausted && "text-rose-700")}>
            {total ? "全程" : "今日"} Token {percent == null ? "用量（不限额）" :
              `预算使用率 ${!exhausted && percent === 100 ? "<100" : percent}%`}
          </span>
          <span className="tabular-nums">
            {used.toLocaleString()}
            {limit > 0 && ` / ${limit.toLocaleString()} · ${remaining < 0 ? "超出" : "剩余"} ${Math.abs(remaining).toLocaleString()}`}
          </span>
          {!closed && exhausted && <span className="w-full text-rose-700">
            {total ? "总预算已用完，请调整并重新审批" : "今日预算已用完"}
          </span>}
        </div>
      )}
    </section>
  );
}
