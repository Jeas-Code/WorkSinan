import {
  CheckCircle2,
  Clock,
  Cpu,
  Gauge,
  Layers,
  Sparkles,
} from "lucide-react";
import type { TaskBoardSummary } from "../../lib/types";
import { formatCompactTokens, formatDuration, formatPercent } from "./helpers";
import { cn, formatUsd } from "../../lib/utils";

interface KpiCardProps {
  label: string;
  value: string;
  sub: string;
  icon: typeof Layers;
  accent: string;
  badge?: string;
}

function KpiCard({ label, value, sub, icon: Icon, accent, badge }: KpiCardProps) {
  return (
    <div className="group relative overflow-hidden rounded-2xl border border-slate-200 bg-white p-4 shadow-sm transition hover:border-slate-300">
      <div className="flex items-start justify-between gap-2">
        <span className="text-[11.5px] font-medium text-slate-500">{label}</span>
        <span
          className={cn(
            "flex h-7 w-7 shrink-0 items-center justify-center rounded-xl",
            accent,
          )}
        >
          <Icon size={15} />
        </span>
      </div>
      <div className="mt-2.5 flex items-baseline gap-2">
        <span className="text-2xl font-semibold tracking-tight text-slate-900">
          {value}
        </span>
        {badge ? (
          <span className="rounded-md bg-slate-100 px-1.5 py-0.5 text-[10.5px] font-medium text-slate-600">
            {badge}
          </span>
        ) : null}
      </div>
      <p className="mt-1.5 truncate text-[11px] text-slate-400" title={sub}>
        {sub}
      </p>
    </div>
  );
}

export function KpiGrid({ summary }: { summary: TaskBoardSummary }) {
  const activeCount = summary.runningCount + summary.waitingReviewCount;
  return (
    <div className="grid grid-cols-2 gap-3.5 lg:grid-cols-3 xl:grid-cols-6">
      <KpiCard
        label="任务总量"
        value={String(summary.totalTasks)}
        badge={`完成率 ${formatPercent(summary.completionRate)}`}
        sub={`已完成 ${summary.doneCount} · 待办 ${summary.todoCount} · 失败 ${summary.failedCount}`}
        icon={Layers}
        accent="bg-indigo-50 text-indigo-600"
      />
      <KpiCard
        label="累计 AI 执行时长"
        value={formatDuration(summary.totalExecSeconds)}
        sub={`共 ${summary.totalRuns} 次执行 · 均耗时 ${formatDuration(summary.avgExecSeconds)}/任务`}
        icon={Clock}
        accent="bg-sky-50 text-sky-600"
      />
      <KpiCard
        label="平均交付周期"
        value={
          summary.avgLeadSeconds != null
            ? formatDuration(summary.avgLeadSeconds)
            : "—"
        }
        sub="从创建任务到审核通过的端到端耗时"
        icon={Gauge}
        accent="bg-violet-50 text-violet-600"
      />
      <KpiCard
        label="一次通过率"
        value={formatPercent(summary.firstPassRate)}
        badge={
          summary.doneCount > 0
            ? `均 ${summary.avgRunsPerDone.toFixed(1)} 轮`
            : undefined
        }
        sub="已完成任务中未触发失败重试的占比"
        icon={CheckCircle2}
        accent="bg-emerald-50 text-emerald-600"
      />
      <KpiCard
        label="进行中 / 待拍板"
        value={String(activeCount)}
        badge={`自动执行 ${formatPercent(summary.autoRunRatio)}`}
        sub={`执行中 ${summary.runningCount} · 待审核 ${summary.waitingReviewCount}`}
        icon={Sparkles}
        accent="bg-amber-50 text-amber-600"
      />
      <KpiCard
        label="资源消耗估算"
        value={formatUsd(summary.totalCostUsd)}
        badge={`${formatCompactTokens(summary.totalTokens)} tok`}
        sub="所选范围内已记录的 Token 与预估费用"
        icon={Cpu}
        accent="bg-teal-50 text-teal-600"
      />
    </div>
  );
}
