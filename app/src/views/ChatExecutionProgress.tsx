import { useEffect, useMemo, useState } from "react";
import {
  AlertCircle,
  Brain,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  FileEdit,
  Globe,
  Layers,
  Loader2,
  MessageSquareText,
  Square,
  Terminal,
  Wrench,
} from "lucide-react";
import { cn } from "../lib/utils";
import {
  createInitialExecutionState,
  EXECUTION_STAGES,
  formatElapsedTime,
  formatStepDuration,
  PHASE_META,
} from "./chatProgress";
import type {
  ExecutionPhase,
  ExecutionProgressState,
  ExecutionStep,
  ExecutionStepKind,
} from "./chatProgress";

interface ChatExecutionProgressProps {
  state?: ExecutionProgressState;
  aborting: boolean;
  onAbort: () => void;
}

function StepKindIcon({ kind, className }: { kind: ExecutionStepKind; className?: string }) {
  switch (kind) {
    case "thinking":
      return <Brain size={12} className={className} />;
    case "command":
      return <Terminal size={12} className={className} />;
    case "tool":
      return <Wrench size={12} className={className} />;
    case "search":
      return <Globe size={12} className={className} />;
    case "file":
      return <FileEdit size={12} className={className} />;
    case "message":
      return <MessageSquareText size={12} className={className} />;
    case "task":
      return <Layers size={12} className={className} />;
    case "error":
      return <AlertCircle size={12} className={className} />;
    default:
      return <CheckCircle2 size={12} className={className} />;
  }
}

function stageMatchesPhase(
  stageKey: "init" | "thinking" | "executing" | "finishing",
  phase: ExecutionPhase,
): boolean {
  if (stageKey === "executing") {
    return phase === "executing" || phase === "waiting";
  }
  return stageKey === phase;
}

export function ChatExecutionProgress({
  state,
  aborting,
  onAbort,
}: ChatExecutionProgressProps) {
  const [fallbackStart] = useState(() => Date.now());
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [stepsExpanded, setStepsExpanded] = useState(true);
  const [showAllSteps, setShowAllSteps] = useState(false);
  const [selectedStage, setSelectedStage] = useState<
    "init" | "thinking" | "executing" | "finishing" | null
  >(null);
  const [expandedDetailIds, setExpandedDetailIds] = useState<Set<string>>(() => new Set());

  useEffect(() => {
    const timer = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => window.clearInterval(timer);
  }, []);

  const progressState = useMemo(
    () => state ?? createInitialExecutionState(fallbackStart),
    [state, fallbackStart],
  );

  const phaseMeta = PHASE_META[progressState.phase];
  const elapsedLabel = formatElapsedTime(nowMs - progressState.startedAt);

  const doneCount = useMemo(
    () => progressState.steps.filter((s) => s.status === "done").length,
    [progressState.steps],
  );
  const runningCount = useMemo(
    () => progressState.steps.filter((s) => s.status === "running").length,
    [progressState.steps],
  );
  const errorCount = useMemo(
    () => progressState.steps.filter((s) => s.status === "error").length,
    [progressState.steps],
  );

  const filteredSteps = useMemo(() => {
    if (!selectedStage) return progressState.steps;
    return progressState.steps.filter((s) => stageMatchesPhase(selectedStage, s.phase));
  }, [progressState.steps, selectedStage]);

  const visibleSteps = useMemo(() => {
    if (showAllSteps || filteredSteps.length <= 4) return filteredSteps;
    return filteredSteps.slice(-4);
  }, [filteredSteps, showAllSteps]);

  const toggleDetail = (step: ExecutionStep) => {
    if (!step.detail) return;
    setExpandedDetailIds((prev) => {
      const next = new Set(prev);
      if (next.has(step.id)) next.delete(step.id);
      else next.add(step.id);
      return next;
    });
  };

  return (
    <div className="space-y-3">
      {/* 顶部：当前阶段 + 实时状态摘要 + 计时器 + 中止按钮 */}
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="inline-flex items-center gap-1.5 rounded-full bg-indigo-50 px-2 py-0.5 text-[10.5px] font-medium text-indigo-700 ring-1 ring-inset ring-indigo-200">
              <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-indigo-500" />
              {phaseMeta.label}
            </span>
            <span className="inline-flex items-center gap-1 font-mono text-[10.5px] text-slate-400">
              <Clock size={10} />
              {elapsedLabel}
            </span>
            <span className="font-mono text-[10.5px] font-semibold text-indigo-600">
              {progressState.percent}%
            </span>
          </div>
          <p className="truncate text-xs font-medium text-slate-700" title={progressState.headline}>
            {progressState.headline}
          </p>
        </div>

        <button
          type="button"
          disabled={aborting}
          onClick={onAbort}
          className="inline-flex shrink-0 items-center gap-1 rounded-lg bg-rose-50 px-2.5 py-1 text-[11px] font-medium text-rose-600 ring-1 ring-inset ring-rose-200 transition hover:bg-rose-100 disabled:cursor-not-allowed disabled:opacity-60"
        >
          {aborting ? <Loader2 size={10} className="animate-spin" /> : <Square size={10} />}
          {aborting ? "中止中…" : "中止"}
        </button>
      </div>

      {/* 动态进度条 + 四阶段可交互里程碑 */}
      <div className="space-y-2">
        <div
          className="relative h-2 w-full overflow-hidden rounded-full bg-slate-100"
          role="progressbar"
          aria-valuenow={progressState.percent}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-label="数字员工执行进度"
        >
          <div
            className="ws-progress-shimmer h-full rounded-full bg-indigo-500 transition-[width] duration-500 ease-out"
            style={{ width: `${Math.max(8, Math.min(100, progressState.percent))}%` }}
          />
        </div>

        <div className="grid grid-cols-4 gap-1.5">
          {EXECUTION_STAGES.map((stage, index) => {
            const isDone = index < phaseMeta.stageIndex;
            const isCurrent = index === phaseMeta.stageIndex;
            const isSelected = selectedStage === stage.key;
            const stageStepCount = progressState.steps.filter((s) =>
              stageMatchesPhase(stage.key, s.phase),
            ).length;

            return (
              <button
                key={stage.key}
                type="button"
                onClick={() => {
                  setStepsExpanded(true);
                  setSelectedStage((prev) => (prev === stage.key ? null : stage.key));
                }}
                title={
                  isSelected
                    ? "点击显示全部阶段步骤"
                    : `点击筛选「${stage.label}」阶段步骤（${stageStepCount} 条）`
                }
                className={cn(
                  "flex items-center justify-center gap-1 rounded-lg border px-1.5 py-1 text-[10.5px] transition",
                  isSelected
                    ? "border-indigo-400 bg-indigo-50 font-semibold text-indigo-700"
                    : isCurrent
                      ? "border-indigo-200 bg-indigo-50/60 font-medium text-indigo-700"
                      : isDone
                        ? "border-emerald-200 bg-emerald-50/70 text-emerald-700"
                        : "border-slate-100 bg-slate-50/70 text-slate-400 hover:border-slate-200",
                )}
              >
                {isDone ? (
                  <Check size={10} className="shrink-0 text-emerald-600" />
                ) : isCurrent ? (
                  <Loader2 size={10} className="shrink-0 animate-spin text-indigo-600" />
                ) : (
                  <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-slate-300" />
                )}
                <span className="truncate">{stage.label}</span>
                {stageStepCount > 0 ? (
                  <span className="rounded bg-white/70 px-1 font-mono text-[9.5px] text-slate-500">
                    {stageStepCount}
                  </span>
                ) : null}
              </button>
            );
          })}
        </div>
      </div>

      {/* 可折叠的执行步骤时间线 */}
      {progressState.steps.length > 0 ? (
        <div className="rounded-xl border border-slate-100 bg-slate-50/70">
          <div className="flex items-center justify-between gap-2 px-3 py-1.5">
            <button
              type="button"
              onClick={() => setStepsExpanded((v) => !v)}
              className="flex min-w-0 items-center gap-1.5 text-[11px] font-medium text-slate-600 transition hover:text-indigo-600"
            >
              {stepsExpanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
              <span>
                执行步骤（已完成 {doneCount} 步
                {runningCount > 0 ? ` · 进行中 ${runningCount} 步` : ""}
                {errorCount > 0 ? ` · 异常 ${errorCount}` : ""}）
              </span>
            </button>
            <div className="flex shrink-0 items-center gap-2">
              {selectedStage ? (
                <button
                  type="button"
                  onClick={() => setSelectedStage(null)}
                  className="text-[10.5px] text-indigo-600 hover:underline"
                >
                  显示全部
                </button>
              ) : null}
              {stepsExpanded && filteredSteps.length > 4 ? (
                <button
                  type="button"
                  onClick={() => setShowAllSteps((v) => !v)}
                  className="text-[10.5px] text-slate-500 hover:text-indigo-600"
                >
                  {showAllSteps ? "仅看最近 4 步" : `展开全部 (${filteredSteps.length})`}
                </button>
              ) : null}
            </div>
          </div>

          {stepsExpanded ? (
            <div className="max-h-52 space-y-1 overflow-y-auto border-t border-slate-100 px-2.5 py-2">
              {visibleSteps.length === 0 ? (
                <p className="py-1 text-center text-[11px] text-slate-400">
                  该阶段暂无记录，点击上方按钮可切回全部步骤
                </p>
              ) : (
                visibleSteps.map((step) => {
                  const hasDetail = Boolean(step.detail);
                  const detailOpen = expandedDetailIds.has(step.id);
                  const duration = formatStepDuration(step, nowMs);

                  return (
                    <div
                      key={step.id}
                      className={cn(
                        "rounded-lg px-2 py-1.5 transition",
                        step.status === "running"
                          ? "bg-white shadow-sm ring-1 ring-indigo-100"
                          : "hover:bg-white/70",
                      )}
                    >
                      <div
                        onClick={() => toggleDetail(step)}
                        className={cn(
                          "flex items-center gap-2 text-[11.5px]",
                          hasDetail && "cursor-pointer",
                        )}
                      >
                        {step.status === "running" ? (
                          <Loader2 size={12} className="shrink-0 animate-spin text-indigo-500" />
                        ) : step.status === "error" ? (
                          <AlertCircle size={12} className="shrink-0 text-rose-500" />
                        ) : (
                          <CheckCircle2 size={12} className="shrink-0 text-emerald-500" />
                        )}

                        <StepKindIcon
                          kind={step.kind}
                          className="shrink-0 text-slate-400"
                        />

                        <span
                          className={cn(
                            "min-w-0 flex-1 truncate",
                            step.status === "running"
                              ? "font-medium text-slate-800"
                              : step.status === "error"
                                ? "text-rose-600"
                                : "text-slate-600",
                          )}
                          title={step.title}
                        >
                          {step.title}
                        </span>

                        {duration ? (
                          <span className="shrink-0 font-mono text-[10px] text-slate-400">
                            {duration}
                          </span>
                        ) : null}

                        {hasDetail ? (
                          <span className="shrink-0 text-slate-400" title="点击展开或收起详情">
                            {detailOpen ? <ChevronDown size={11} /> : <ChevronRight size={11} />}
                          </span>
                        ) : null}
                      </div>

                      {hasDetail && detailOpen ? (
                        <div className="mt-1.5 break-all rounded-md bg-slate-100/90 px-2.5 py-1.5 font-mono text-[10.5px] leading-4 text-slate-600">
                          {step.detail}
                        </div>
                      ) : null}
                    </div>
                  );
                })
              )}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
