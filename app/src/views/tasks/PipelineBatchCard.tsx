import { Fragment, useState } from "react";
import type { ReactNode } from "react";
import { ArrowRight, ChevronDown, ChevronRight, GitBranch, Loader2, Sparkles } from "lucide-react";
import { cn, TASK_STATUS_META } from "../../lib/utils";
import type { TaskItem } from "../../lib/types";
import type { PipelineBatch, PipelineOverallStatus } from "./autonomyHelpers";

const OVERALL_BADGE: Record<
  PipelineOverallStatus,
  { label: string; className: string; barColor: string }
> = {
  failed: {
    label: "有失败阻塞",
    className: "bg-rose-50 text-rose-700 ring-rose-200",
    barColor: "bg-rose-500",
  },
  running: {
    label: "执行中",
    className: "bg-blue-50 text-blue-700 ring-blue-200",
    barColor: "bg-blue-500",
  },
  waiting_review: {
    label: "待审核",
    className: "bg-violet-50 text-violet-700 ring-violet-200",
    barColor: "bg-violet-500",
  },
  done: {
    label: "已完成",
    className: "bg-emerald-50 text-emerald-700 ring-emerald-200",
    barColor: "bg-emerald-500",
  },
  todo: {
    label: "待启动",
    className: "bg-slate-100 text-slate-600 ring-slate-200",
    barColor: "bg-slate-400",
  },
};

function shortStepLabel(title: string, idx: number): string {
  const bracket = /^\[([^\]]+)\]/.exec(title);
  if (bracket) return bracket[1];
  const cleaned = title.trim();
  return cleaned.length > 14 ? `${cleaned.slice(0, 14)}…` : cleaned || `步骤 ${idx + 1}`;
}

export function PipelineBatchCard({
  batch,
  defaultExpanded = true,
  renderTask,
  onDistillBatch,
  distilling = false,
}: {
  batch: PipelineBatch;
  defaultExpanded?: boolean;
  renderTask: (task: TaskItem, index: number) => ReactNode;
  onDistillBatch?: (batch: PipelineBatch) => void;
  distilling?: boolean;
}) {
  const [expanded, setExpanded] = useState(defaultExpanded);
  const badge = OVERALL_BADGE[batch.overallStatus];

  return (
    <section className="overflow-hidden rounded-2xl border border-indigo-200/80 bg-white/90 shadow-sm">
      <div className="px-4 py-3 transition hover:bg-indigo-50/40">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <button
            type="button"
            onClick={() => setExpanded((v) => !v)}
            className="flex min-w-0 flex-1 items-center gap-2 text-left"
          >
            {expanded ? (
              <ChevronDown size={15} className="shrink-0 text-indigo-500" />
            ) : (
              <ChevronRight size={15} className="shrink-0 text-slate-400" />
            )}
            <GitBranch size={14} className="shrink-0 text-indigo-600" />
            <h3 className="truncate text-sm font-semibold text-slate-900">{batch.title}</h3>
            <span
              className={cn(
                "shrink-0 rounded-md px-1.5 py-0.5 text-[10px] font-medium ring-1 ring-inset",
                badge.className,
              )}
            >
              {badge.label}
            </span>
          </button>
          <div className="flex items-center gap-2.5 text-[11px] text-slate-500">
            {onDistillBatch ? (
              <button
                type="button"
                disabled={distilling}
                onClick={() => onDistillBatch(batch)}
                title="将整条流水线批次的步骤、验收与反例反向提炼为可复用 SOP"
                className="inline-flex items-center gap-1 rounded-md border border-indigo-200 bg-indigo-50/80 px-2 py-0.5 text-[11px] font-medium text-indigo-700 transition hover:bg-indigo-100 disabled:opacity-50"
              >
                {distilling ? (
                  <Loader2 size={11} className="animate-spin" />
                ) : (
                  <Sparkles size={11} />
                )}
                提炼 SOP
              </button>
            ) : null}
            <span>
              已完成 {batch.doneCount} / {batch.total} 步
            </span>
            <div className="h-1.5 w-24 overflow-hidden rounded-full bg-slate-200">
              <div
                className={cn("h-full rounded-full transition-all", badge.barColor)}
                style={{ width: `${batch.progressPercent}%` }}
              />
            </div>
            <span className="w-8 text-right font-mono text-[10.5px]">
              {batch.progressPercent}%
            </span>
          </div>
        </div>

        <button
          type="button"
          onClick={() => setExpanded((v) => !v)}
          className="mt-2 flex w-full flex-wrap items-center gap-1 pl-6 text-left"
        >
          {batch.tasks.map((step, idx) => {
            const meta = TASK_STATUS_META[step.status];
            return (
              <Fragment key={step.id}>
                {idx > 0 ? <ArrowRight size={10} className="shrink-0 text-slate-300" /> : null}
                <span
                  title={`${step.title}（${meta.label}）`}
                  className="inline-flex items-center gap-1.5 rounded-md bg-slate-50 px-2 py-0.5 text-[10.5px] text-slate-600 ring-1 ring-inset ring-slate-200"
                >
                  <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", meta.dot)} />
                  <span>{shortStepLabel(step.title, idx)}</span>
                </span>
              </Fragment>
            );
          })}
        </button>
      </div>

      {expanded ? (
        <div className="space-y-2.5 border-t border-indigo-100 bg-slate-50/50 p-3">
          {batch.tasks.map((task, idx) => (
            <div key={task.id} className="flex items-start gap-2.5">
              <div className="mt-4 flex flex-col items-center">
                <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-indigo-600 text-[10px] font-bold text-white">
                  {idx + 1}
                </span>
              </div>
              <div className="min-w-0 flex-1">{renderTask(task, idx)}</div>
            </div>
          ))}
        </div>
      ) : null}
    </section>
  );
}
