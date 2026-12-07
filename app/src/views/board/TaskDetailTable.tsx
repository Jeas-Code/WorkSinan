import { useMemo, useState } from "react";
import { ArrowDown, ArrowUp, Clock, Flame, List } from "lucide-react";
import type { TaskBoardTaskRow } from "../../lib/types";
import { cn, formatUsd } from "../../lib/utils";
import {
  formatDuration,
  PRIORITY_VISUALS,
  sortBoardTasks,
  STATUS_VISUALS,
  workDirShortName,
} from "./helpers";
import type { BoardSortKey } from "./helpers";

interface Props {
  tasks: TaskBoardTaskRow[];
}

export function TaskDetailTable({ tasks }: Props) {
  const [mode, setMode] = useState<"table" | "topSlow">("table");
  const [sortBy, setSortBy] = useState<BoardSortKey>("createdAt");
  const [asc, setAsc] = useState(false);

  const sorted = useMemo(
    () => sortBoardTasks(tasks, sortBy, asc),
    [tasks, sortBy, asc],
  );

  const topSlow = useMemo(
    () =>
      [...tasks]
        .filter((t) => t.execSeconds > 0)
        .sort((a, b) => b.execSeconds - a.execSeconds)
        .slice(0, 10),
    [tasks],
  );
  const maxSlowSeconds = Math.max(1, ...topSlow.map((t) => t.execSeconds));

  const toggleSort = (key: BoardSortKey) => {
    if (sortBy === key) {
      setAsc((v) => !v);
    } else {
      setSortBy(key);
      setAsc(false);
    }
  };

  const SortButton = ({ col, label }: { col: BoardSortKey; label: string }) => {
    const active = sortBy === col;
    return (
      <button
        type="button"
        onClick={() => toggleSort(col)}
        className={cn(
          "inline-flex items-center gap-1 transition hover:text-slate-700",
          active ? "font-semibold text-indigo-600" : "text-slate-400",
        )}
      >
        {label}
        {active ? (
          asc ? (
            <ArrowUp size={11} />
          ) : (
            <ArrowDown size={11} />
          )
        ) : null}
      </button>
    );
  };

  return (
    <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-slate-900">
            任务明细与耗时排行
          </h2>
          <p className="mt-0.5 text-[11px] text-slate-400">
            当前筛选命中 {tasks.length} 个任务；支持按执行时长、交付周期、轮次与费用排序
          </p>
        </div>
        <div className="inline-flex rounded-xl bg-slate-100 p-1 text-xs">
          <button
            type="button"
            onClick={() => setMode("table")}
            className={cn(
              "inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-[11.5px] font-medium transition",
              mode === "table"
                ? "bg-white text-slate-900 shadow-sm"
                : "text-slate-500 hover:text-slate-700",
            )}
          >
            <List size={13} /> 明细列表
          </button>
          <button
            type="button"
            onClick={() => setMode("topSlow")}
            className={cn(
              "inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-[11.5px] font-medium transition",
              mode === "topSlow"
                ? "bg-white text-slate-900 shadow-sm"
                : "text-slate-500 hover:text-slate-700",
            )}
          >
            <Flame size={13} /> 耗时排行 Top 10
          </button>
        </div>
      </div>

      {tasks.length === 0 ? (
        <div className="mt-4 rounded-xl border border-dashed border-slate-200 py-10 text-center text-xs text-slate-400">
          没有符合当前筛选条件的任务
        </div>
      ) : mode === "topSlow" ? (
        topSlow.length === 0 ? (
          <div className="mt-4 rounded-xl border border-dashed border-slate-200 py-10 text-center text-xs text-slate-400">
            当前筛选范围内尚无已记录执行时长的任务
          </div>
        ) : (
          <div className="mt-4 space-y-2.5">
            {topSlow.map((task, idx) => {
              const statusVis = STATUS_VISUALS[task.status] ?? STATUS_VISUALS.todo;
              const widthPct = Math.max(4, (task.execSeconds / maxSlowSeconds) * 100);
              return (
                <div
                  key={task.id}
                  className="rounded-xl border border-slate-100 bg-slate-50/60 px-3.5 py-2.5"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                    <div className="flex min-w-0 items-center gap-2">
                      <span
                        className={cn(
                          "flex h-5 w-5 shrink-0 items-center justify-center rounded-md font-mono text-[10.5px] font-semibold",
                          idx < 3
                            ? "bg-amber-100 text-amber-800"
                            : "bg-slate-200 text-slate-600",
                        )}
                      >
                        {idx + 1}
                      </span>
                      <span className="truncate font-medium text-slate-800">
                        {task.title}
                      </span>
                      <span
                        className={cn(
                          "shrink-0 rounded-md px-1.5 py-0.5 text-[10px] font-medium",
                          statusVis.badgeClass,
                        )}
                      >
                        {statusVis.label}
                      </span>
                      <span className="shrink-0 rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500">
                        {task.toolName}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-3 font-mono text-[11px] text-slate-600">
                      <span className="inline-flex items-center gap-1 font-semibold text-slate-900">
                        <Clock size={12} className="text-sky-500" />
                        {formatDuration(task.execSeconds)}
                      </span>
                      <span className="text-slate-400">{task.runCount} 轮</span>
                      {task.leadSeconds != null ? (
                        <span className="text-slate-400">
                          交付 {formatDuration(task.leadSeconds)}
                        </span>
                      ) : null}
                    </div>
                  </div>
                  <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-slate-200/70">
                    <div
                      className="h-full rounded-full bg-gradient-to-r from-sky-500 to-indigo-500"
                      style={{ width: `${widthPct}%` }}
                    />
                  </div>
                </div>
              );
            })}
          </div>
        )
      ) : (
        <div className="mt-4 overflow-x-auto">
          <table className="w-full min-w-[820px] border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-slate-100 text-[11px] font-medium text-slate-400">
                <th className="pb-2.5 pr-3">任务标题</th>
                <th className="w-20 pb-2.5 pr-3">状态</th>
                <th className="w-16 pb-2.5 pr-3">
                  <SortButton col="priority" label="优先级" />
                </th>
                <th className="w-28 pb-2.5 pr-3">AI 工具</th>
                <th className="w-32 pb-2.5 pr-3">分类 / 目录</th>
                <th className="w-16 pb-2.5 pr-3 text-right">
                  <SortButton col="runCount" label="轮次" />
                </th>
                <th className="w-24 pb-2.5 pr-3 text-right">
                  <SortButton col="execSeconds" label="执行耗时" />
                </th>
                <th className="w-24 pb-2.5 pr-3 text-right">
                  <SortButton col="leadSeconds" label="交付周期" />
                </th>
                <th className="w-20 pb-2.5 pr-3 text-right">
                  <SortButton col="costUsd" label="费用" />
                </th>
                <th className="w-28 pb-2.5 text-right">
                  <SortButton col="createdAt" label="创建时间" />
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-100">
              {sorted.map((task) => {
                const statusVis = STATUS_VISUALS[task.status] ?? STATUS_VISUALS.todo;
                const prioVis = PRIORITY_VISUALS[task.priority] ?? PRIORITY_VISUALS[0];
                return (
                  <tr key={task.id} className="hover:bg-slate-50">
                    <td className="py-2.5 pr-3">
                      <div className="max-w-[240px] truncate font-medium text-slate-800" title={task.title}>
                        {task.title}
                      </div>
                      <div className="mt-0.5 flex flex-wrap items-center gap-1">
                        {task.sourceGroupId ? (
                          <span className="rounded bg-sky-50 px-1.5 py-0.5 text-[10px] font-medium text-sky-700">
                            群聊
                          </span>
                        ) : null}
                        {task.employeeName ? (
                          <span className="rounded bg-violet-50 px-1.5 py-0.5 text-[10px] text-violet-700">
                            {task.employeeName}
                          </span>
                        ) : null}
                        {task.retryCount > 0 ? (
                          <span className="text-[10px] text-amber-600">
                            重试 {task.retryCount} 次
                          </span>
                        ) : null}
                      </div>
                    </td>
                    <td className="py-2.5 pr-3">
                      <span
                        className={cn(
                          "inline-block rounded-md px-1.5 py-0.5 text-[10.5px] font-medium",
                          statusVis.badgeClass,
                        )}
                      >
                        {statusVis.label}
                      </span>
                    </td>
                    <td className="py-2.5 pr-3">
                      <span
                        className={cn(
                          "inline-block rounded-md px-1.5 py-0.5 text-[10.5px] font-medium",
                          prioVis.badgeClass,
                        )}
                      >
                        {prioVis.label}
                      </span>
                    </td>
                    <td className="py-2.5 pr-3 text-slate-600">{task.toolName}</td>
                    <td className="py-2.5 pr-3">
                      <div className="flex flex-wrap gap-1">
                        {task.tags.slice(0, 2).map((tag) => (
                          <span
                            key={tag}
                            className="rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] text-indigo-700"
                          >
                            {tag}
                          </span>
                        ))}
                        {task.tags.length > 2 ? (
                          <span className="text-[10px] text-slate-400">
                            +{task.tags.length - 2}
                          </span>
                        ) : null}
                      </div>
                      {task.workDir ? (
                        <div
                          className="mt-0.5 max-w-[130px] truncate text-[10px] text-slate-400"
                          title={task.workDir}
                        >
                          {workDirShortName(task.workDir)}
                        </div>
                      ) : null}
                    </td>
                    <td className="py-2.5 pr-3 text-right font-mono text-slate-600">
                      {task.runCount}
                    </td>
                    <td className="py-2.5 pr-3 text-right font-mono font-medium text-slate-800">
                      {task.execSeconds > 0 ? formatDuration(task.execSeconds) : "—"}
                    </td>
                    <td className="py-2.5 pr-3 text-right font-mono text-slate-500">
                      {task.leadSeconds != null ? formatDuration(task.leadSeconds) : "—"}
                    </td>
                    <td className="py-2.5 pr-3 text-right font-mono text-slate-500">
                      {task.costUsd > 0 ? formatUsd(task.costUsd) : "—"}
                    </td>
                    <td className="py-2.5 text-right font-mono text-[11px] text-slate-400">
                      {task.createdAt.slice(5, 16)}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
