import { useMemo, useState } from "react";
import type { DailyTrendPoint, DimensionStat, TaskStatus } from "../../lib/types";
import { cn } from "../../lib/utils";
import {
  formatDuration,
  formatPercent,
  PRIORITY_VISUALS,
  STATUS_VISUALS,
} from "./helpers";

interface Props {
  dailyTrend: DailyTrendPoint[];
  byStatus: DimensionStat[];
  byPriority: DimensionStat[];
  totalTasks: number;
  activeStatus: string;
  activePriority: number | null;
  onSelectStatus: (status: string) => void;
  onSelectPriority: (priority: number | null) => void;
}

type TrendMetric = "tasks" | "duration";

export function TrendAndStatusSection({
  dailyTrend,
  byStatus,
  byPriority,
  totalTasks,
  activeStatus,
  activePriority,
  onSelectStatus,
  onSelectPriority,
}: Props) {
  const [metric, setMetric] = useState<TrendMetric>("tasks");
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  const maxVal = useMemo(() => {
    if (dailyTrend.length === 0) return 1;
    if (metric === "tasks") {
      return Math.max(
        1,
        ...dailyTrend.map((d) => Math.max(d.createdCount, d.doneCount)),
      );
    }
    return Math.max(60, ...dailyTrend.map((d) => d.execSeconds));
  }, [dailyTrend, metric]);

  const hovered = hoverIdx != null ? dailyTrend[hoverIdx] ?? null : null;

  // Donut segments
  const donutSegments = useMemo(() => {
    const r = 46;
    const circumference = 2 * Math.PI * r;
    let offset = 0;
    return byStatus
      .filter((s) => s.taskCount > 0)
      .map((s) => {
        const ratio = totalTasks > 0 ? s.taskCount / totalTasks : 0;
        const len = ratio * circumference;
        const visual = STATUS_VISUALS[s.key as TaskStatus] ?? STATUS_VISUALS.todo;
        const seg = {
          key: s.key,
          label: s.label,
          count: s.taskCount,
          ratio,
          color: visual.color,
          dasharray: `${len} ${Math.max(0, circumference - len)}`,
          dashoffset: -offset,
        };
        offset += len;
        return seg;
      });
  }, [byStatus, totalTasks]);

  const chartWidth = 560;
  const chartHeight = 168;
  const padLeft = 10;
  const padRight = 10;
  const padTop = 14;
  const padBottom = 24;
  const innerW = chartWidth - padLeft - padRight;
  const innerH = chartHeight - padTop - padBottom;
  const slotW = dailyTrend.length > 0 ? innerW / dailyTrend.length : innerW;

  const labelStep = Math.max(1, Math.ceil(dailyTrend.length / 7));

  return (
    <div className="grid gap-5 lg:grid-cols-12">
      {/* 左侧：每日产出与耗时趋势 */}
      <section className="flex flex-col rounded-2xl border border-slate-200 bg-white p-5 shadow-sm lg:col-span-7">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-slate-900">
              每日产出与执行趋势
            </h2>
            <p className="mt-0.5 text-[11px] text-slate-400">
              {metric === "tasks"
                ? "对比每日新建任务数与审核完成数，衡量吞吐节奏"
                : "每日 AI 执行累计时长与运行轮次分布"}
            </p>
          </div>
          <div className="inline-flex rounded-lg bg-slate-100 p-0.5 text-[11px]">
            <button
              type="button"
              onClick={() => setMetric("tasks")}
              className={cn(
                "rounded-md px-2.5 py-1 font-medium transition",
                metric === "tasks"
                  ? "bg-white text-slate-900 shadow-sm"
                  : "text-slate-500 hover:text-slate-700",
              )}
            >
              任务吞吐
            </button>
            <button
              type="button"
              onClick={() => setMetric("duration")}
              className={cn(
                "rounded-md px-2.5 py-1 font-medium transition",
                metric === "duration"
                  ? "bg-white text-slate-900 shadow-sm"
                  : "text-slate-500 hover:text-slate-700",
              )}
            >
              执行耗时
            </button>
          </div>
        </div>

        {/* 图例 & 悬停数值条 */}
        <div className="mt-3 flex min-h-[22px] flex-wrap items-center justify-between gap-2 text-[11px]">
          <div className="flex items-center gap-4 text-slate-500">
            {metric === "tasks" ? (
              <>
                <span className="inline-flex items-center gap-1.5">
                  <span className="h-2.5 w-2.5 rounded-sm bg-indigo-400/80" />
                  新建任务
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="h-2.5 w-2.5 rounded-sm bg-emerald-500" />
                  完成任务
                </span>
              </>
            ) : (
              <span className="inline-flex items-center gap-1.5">
                <span className="h-2.5 w-2.5 rounded-sm bg-sky-500" />
                AI 执行时长
              </span>
            )}
          </div>
          {hovered ? (
            <div className="rounded-md bg-slate-100 px-2 py-0.5 text-[11px] font-medium text-slate-700">
              {hovered.date}：新建 {hovered.createdCount} · 完成 {hovered.doneCount} · 执行{" "}
              {hovered.runCount} 次（{formatDuration(hovered.execSeconds)}）
            </div>
          ) : (
            <span className="text-[10.5px] text-slate-400">
              悬停柱状图查看单日明细
            </span>
          )}
        </div>

        <div className="mt-2 flex-1">
          <svg
            viewBox={`0 0 ${chartWidth} ${chartHeight}`}
            className="h-44 w-full overflow-visible"
            onMouseLeave={() => setHoverIdx(null)}
          >
            {/* 水平参考线 */}
            {[0, 0.25, 0.5, 0.75, 1].map((t) => {
              const y = padTop + innerH * (1 - t);
              return (
                <line
                  key={t}
                  x1={padLeft}
                  y1={y}
                  x2={chartWidth - padRight}
                  y2={y}
                  stroke="currentColor"
                  className="text-slate-200/80"
                  strokeDasharray={t === 0 ? undefined : "3 3"}
                  strokeWidth={1}
                />
              );
            })}

            {dailyTrend.map((point, idx) => {
              const x = padLeft + idx * slotW;
              const isHover = hoverIdx === idx;
              const barGap = Math.max(1, Math.min(3, slotW * 0.1));
              const maxBarW = Math.min(18, Math.max(3, slotW * 0.34));
              const center = x + slotW / 2;

              return (
                <g
                  key={point.date}
                  onMouseEnter={() => setHoverIdx(idx)}
                  className="cursor-pointer"
                >
                  <rect
                    x={x}
                    y={padTop}
                    width={slotW}
                    height={innerH}
                    fill={isHover ? "rgba(99, 102, 241, 0.08)" : "transparent"}
                    rx={4}
                  />
                  {metric === "tasks" ? (
                    <>
                      {point.createdCount > 0 ? (
                        <rect
                          x={center - maxBarW - barGap / 2}
                          y={padTop + innerH - (point.createdCount / maxVal) * innerH}
                          width={maxBarW}
                          height={Math.max(2, (point.createdCount / maxVal) * innerH)}
                          rx={3}
                          fill={isHover ? "#6366f1" : "#818cf8"}
                        />
                      ) : null}
                      {point.doneCount > 0 ? (
                        <rect
                          x={center + barGap / 2}
                          y={padTop + innerH - (point.doneCount / maxVal) * innerH}
                          width={maxBarW}
                          height={Math.max(2, (point.doneCount / maxVal) * innerH)}
                          rx={3}
                          fill={isHover ? "#059669" : "#10b981"}
                        />
                      ) : null}
                    </>
                  ) : point.execSeconds > 0 ? (
                    <rect
                      x={center - Math.min(22, slotW * 0.55) / 2}
                      y={padTop + innerH - (point.execSeconds / maxVal) * innerH}
                      width={Math.min(22, Math.max(4, slotW * 0.55))}
                      height={Math.max(2, (point.execSeconds / maxVal) * innerH)}
                      rx={3}
                      fill={isHover ? "#0284c7" : "#38bdf8"}
                    />
                  ) : null}

                  {idx % labelStep === 0 || idx === dailyTrend.length - 1 ? (
                    <text
                      x={center}
                      y={chartHeight - 5}
                      textAnchor="middle"
                      fontSize={9.5}
                      fill="currentColor"
                      className="text-slate-400"
                    >
                      {point.date.slice(5)}
                    </text>
                  ) : null}
                </g>
              );
            })}
          </svg>
        </div>
      </section>

      {/* 右侧：状态分布环形图 + 优先级分布 */}
      <section className="flex flex-col justify-between rounded-2xl border border-slate-200 bg-white p-5 shadow-sm lg:col-span-5">
        <div>
          <div className="flex items-center justify-between">
            <h2 className="text-sm font-semibold text-slate-900">
              状态与优先级分布
            </h2>
            <span className="text-[10.5px] text-slate-400">
              点击条目可联动筛选
            </span>
          </div>

          <div className="mt-4 flex items-center gap-5">
            <div className="relative h-28 w-28 shrink-0">
              <svg viewBox="0 0 120 120" className="h-full w-full -rotate-90">
                <circle
                  cx={60}
                  cy={60}
                  r={46}
                  fill="none"
                  stroke="currentColor"
                  className="text-slate-100"
                  strokeWidth={14}
                />
                {donutSegments.map((seg) => (
                  <circle
                    key={seg.key}
                    cx={60}
                    cy={60}
                    r={46}
                    fill="none"
                    stroke={seg.color}
                    strokeWidth={activeStatus === seg.key ? 16 : 14}
                    strokeDasharray={seg.dasharray}
                    strokeDashoffset={seg.dashoffset}
                    className="cursor-pointer transition-all"
                    onClick={() =>
                      onSelectStatus(activeStatus === seg.key ? "all" : seg.key)
                    }
                  />
                ))}
              </svg>
              <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">
                <span className="text-xl font-semibold text-slate-900">
                  {totalTasks}
                </span>
                <span className="text-[10px] text-slate-400">总任务</span>
              </div>
            </div>

            <div className="flex-1 space-y-1.5">
              {byStatus.map((item) => {
                const visual =
                  STATUS_VISUALS[item.key as TaskStatus] ?? STATUS_VISUALS.todo;
                const selected = activeStatus === item.key;
                const pct = totalTasks > 0 ? item.taskCount / totalTasks : 0;
                return (
                  <button
                    key={item.key}
                    type="button"
                    onClick={() => onSelectStatus(selected ? "all" : item.key)}
                    className={cn(
                      "flex w-full items-center justify-between rounded-lg px-2 py-1 text-left text-xs transition",
                      selected
                        ? "bg-indigo-50 ring-1 ring-inset ring-indigo-200"
                        : "hover:bg-slate-50",
                    )}
                  >
                    <span className="flex items-center gap-2 text-slate-700">
                      <span
                        className="h-2.5 w-2.5 rounded-full"
                        style={{ backgroundColor: visual.color }}
                      />
                      {item.label}
                    </span>
                    <span className="flex items-center gap-2 font-mono text-[11px] text-slate-500">
                      <strong className="font-semibold text-slate-800">
                        {item.taskCount}
                      </strong>
                      <span className="w-9 text-right text-slate-400">
                        {formatPercent(pct)}
                      </span>
                    </span>
                  </button>
                );
              })}
            </div>
          </div>
        </div>

        <div className="mt-4 border-t border-slate-100 pt-3.5">
          <div className="mb-2 flex items-center justify-between text-[11px] font-medium text-slate-500">
            <span>优先级分布</span>
            {activePriority != null ? (
              <button
                type="button"
                onClick={() => onSelectPriority(null)}
                className="text-indigo-600 hover:underline"
              >
                清除优先级筛选
              </button>
            ) : null}
          </div>
          <div className="grid grid-cols-3 gap-2">
            {byPriority.map((item) => {
              const prioNum = Number(item.key);
              const visual = PRIORITY_VISUALS[prioNum] ?? PRIORITY_VISUALS[0];
              const selected = activePriority === prioNum;
              return (
                <button
                  key={item.key}
                  type="button"
                  onClick={() => onSelectPriority(selected ? null : prioNum)}
                  className={cn(
                    "rounded-xl border px-2.5 py-2 text-left transition",
                    selected
                      ? "border-indigo-400 bg-indigo-50/70"
                      : "border-slate-200 hover:bg-slate-50",
                  )}
                >
                  <div className="flex items-center justify-between text-[11px]">
                    <span className="font-medium text-slate-700">{item.label}</span>
                    <span className="font-mono font-semibold text-slate-900">
                      {item.taskCount}
                    </span>
                  </div>
                  <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-slate-100">
                    <div
                      className={cn("h-full rounded-full", visual.barClass)}
                      style={{
                        width: `${totalTasks > 0 ? Math.max(item.taskCount > 0 ? 6 : 0, (item.taskCount / totalTasks) * 100) : 0}%`,
                      }}
                    />
                  </div>
                  <p className="mt-1 text-[10px] text-slate-400">
                    完成 {formatPercent(item.completionRate)}
                  </p>
                </button>
              );
            })}
          </div>
        </div>
      </section>
    </div>
  );
}
