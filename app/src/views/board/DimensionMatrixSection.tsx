import { useState } from "react";
import { Bot, Flag, FolderKanban, Tag, Users } from "lucide-react";
import type { DimensionStat, ToolDimensionStat } from "../../lib/types";
import { cn, formatUsd } from "../../lib/utils";
import { formatCompactTokens, formatDuration, formatPercent } from "./helpers";

export type DimensionTab = "tool" | "employee" | "tag" | "workDir" | "priority";

interface Props {
  byTool: ToolDimensionStat[];
  byEmployee: DimensionStat[];
  byTag: DimensionStat[];
  byWorkDir: DimensionStat[];
  byPriority: DimensionStat[];
  activeTool: string;
  activeEmployee: string;
  activeTag: string;
  activeWorkDir: string;
  activePriority: number | null;
  onSelectTool: (key: string) => void;
  onSelectEmployee: (key: string) => void;
  onSelectTag: (key: string) => void;
  onSelectWorkDir: (key: string) => void;
  onSelectPriority: (prio: number | null) => void;
}

const TABS: Array<{ key: DimensionTab; label: string; icon: typeof Bot }> = [
  { key: "tool", label: "按 AI 工具", icon: Bot },
  { key: "employee", label: "按数字员工", icon: Users },
  { key: "tag", label: "按分类标签", icon: Tag },
  { key: "workDir", label: "按工作目录", icon: FolderKanban },
  { key: "priority", label: "按优先级", icon: Flag },
];

function StatusMiniBar({ item }: { item: DimensionStat }) {
  const total = Math.max(1, item.taskCount);
  const segs = [
    { count: item.doneCount, cls: "bg-emerald-500", title: `已完成 ${item.doneCount}` },
    {
      count: item.waitingReviewCount,
      cls: "bg-violet-500",
      title: `待审核 ${item.waitingReviewCount}`,
    },
    { count: item.runningCount, cls: "bg-blue-500", title: `执行中 ${item.runningCount}` },
    { count: item.todoCount, cls: "bg-slate-300", title: `待办 ${item.todoCount}` },
    { count: item.failedCount, cls: "bg-rose-500", title: `失败 ${item.failedCount}` },
  ];
  return (
    <div className="flex h-2 w-full overflow-hidden rounded-full bg-slate-100">
      {segs.map((seg, i) =>
        seg.count > 0 ? (
          <div
            key={i}
            title={seg.title}
            className={cn("h-full transition-all", seg.cls)}
            style={{ width: `${(seg.count / total) * 100}%` }}
          />
        ) : null,
      )}
    </div>
  );
}

export function DimensionMatrixSection({
  byTool,
  byEmployee,
  byTag,
  byWorkDir,
  byPriority,
  activeTool,
  activeEmployee,
  activeTag,
  activeWorkDir,
  activePriority,
  onSelectTool,
  onSelectEmployee,
  onSelectTag,
  onSelectWorkDir,
  onSelectPriority,
}: Props) {
  const [tab, setTab] = useState<DimensionTab>("tool");

  const items: DimensionStat[] =
    tab === "tool"
      ? byTool
      : tab === "employee"
        ? byEmployee
        : tab === "tag"
          ? byTag
          : tab === "workDir"
            ? byWorkDir
            : byPriority;

  const maxExec = Math.max(1, ...items.map((item) => item.totalExecSeconds));

  const isRowSelected = (key: string): boolean => {
    if (tab === "tool") return activeTool === key;
    if (tab === "employee") return activeEmployee === key;
    if (tab === "tag") return activeTag === key;
    if (tab === "workDir") return activeWorkDir === key;
    return activePriority === Number(key);
  };

  const handleRowClick = (key: string) => {
    if (tab === "tool") {
      onSelectTool(activeTool === key ? "all" : key);
    } else if (tab === "employee") {
      onSelectEmployee(activeEmployee === key ? "all" : key);
    } else if (tab === "tag") {
      onSelectTag(activeTag === key ? "all" : key);
    } else if (tab === "workDir") {
      onSelectWorkDir(activeWorkDir === key ? "all" : key);
    } else {
      const n = Number(key);
      onSelectPriority(activePriority === n ? null : n);
    }
  };

  return (
    <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-slate-900">
            多维度效率与分布对比
          </h2>
          <p className="mt-0.5 text-[11px] text-slate-400">
            切换维度查看任务量、完成率、累计耗时、平均单任务耗时与资源开销，点击任意行可联动过滤
          </p>
        </div>
        <div className="inline-flex flex-wrap rounded-xl bg-slate-100 p-1 text-xs">
          {TABS.map((t) => {
            const Icon = t.icon;
            const active = tab === t.key;
            return (
              <button
                key={t.key}
                type="button"
                onClick={() => setTab(t.key)}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-[11.5px] font-medium transition",
                  active
                    ? "bg-white text-slate-900 shadow-sm"
                    : "text-slate-500 hover:text-slate-700",
                )}
              >
                <Icon size={13} />
                {t.label}
              </button>
            );
          })}
        </div>
      </div>

      {items.length === 0 ? (
        <div className="mt-4 rounded-xl border border-dashed border-slate-200 py-8 text-center text-xs text-slate-400">
          当前筛选条件下暂无该维度的统计数据
        </div>
      ) : (
        <div className="mt-4 overflow-x-auto">
          <table className="w-full min-w-[680px] border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-slate-100 text-[11px] font-medium text-slate-400">
                <th className="pb-2.5 pr-3">维度项</th>
                <th className="w-24 pb-2.5 pr-3 text-right">任务数</th>
                <th className="w-40 pb-2.5 pr-4">状态构成</th>
                <th className="w-24 pb-2.5 pr-3 text-right">完成率</th>
                <th className="w-20 pb-2.5 pr-3 text-right">执行轮次</th>
                <th className="w-40 pb-2.5 pr-3">累计执行耗时</th>
                <th className="w-24 pb-2.5 pr-3 text-right">均耗时/任务</th>
                {tab === "tool" ? (
                  <th className="w-32 pb-2.5 text-right">Token / 费用</th>
                ) : null}
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-100">
              {items.map((item) => {
                const selected = isRowSelected(item.key);
                const toolItem = tab === "tool" ? (item as ToolDimensionStat) : null;
                const execWidth =
                  item.totalExecSeconds > 0
                    ? Math.max(4, (item.totalExecSeconds / maxExec) * 100)
                    : 0;
                return (
                  <tr
                    key={item.key}
                    onClick={() => handleRowClick(item.key)}
                    className={cn(
                      "cursor-pointer transition",
                      selected ? "bg-indigo-50/70" : "hover:bg-slate-50",
                    )}
                  >
                    <td className="py-3 pr-3">
                      <div className="flex items-center gap-2">
                        <span
                          className="max-w-[200px] truncate font-medium text-slate-800"
                          title={tab === "workDir" ? item.key : item.label}
                        >
                          {item.label}
                        </span>
                        {toolItem && toolItem.mode !== "none" ? (
                          <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] uppercase text-slate-500">
                            {toolItem.mode}
                          </span>
                        ) : null}
                        {selected ? (
                          <span className="rounded bg-indigo-100 px-1.5 py-0.5 text-[10px] font-medium text-indigo-700">
                            已筛选
                          </span>
                        ) : null}
                      </div>
                    </td>
                    <td className="py-3 pr-3 text-right font-mono font-semibold text-slate-900">
                      {item.taskCount}
                    </td>
                    <td className="py-3 pr-4">
                      <StatusMiniBar item={item} />
                      <div className="mt-1 flex items-center gap-2 text-[10px] text-slate-400">
                        <span>完 {item.doneCount}</span>
                        {item.runningCount > 0 ? (
                          <span className="text-blue-600">跑 {item.runningCount}</span>
                        ) : null}
                        {item.waitingReviewCount > 0 ? (
                          <span className="text-violet-600">
                            审 {item.waitingReviewCount}
                          </span>
                        ) : null}
                        {item.failedCount > 0 ? (
                          <span className="text-rose-600">败 {item.failedCount}</span>
                        ) : null}
                      </div>
                    </td>
                    <td className="py-3 pr-3 text-right">
                      <span
                        className={cn(
                          "inline-block rounded-md px-1.5 py-0.5 font-mono text-[11px] font-medium",
                          item.completionRate >= 0.8
                            ? "bg-emerald-50 text-emerald-700"
                            : item.completionRate >= 0.5
                              ? "bg-sky-50 text-sky-700"
                              : "bg-slate-100 text-slate-600",
                        )}
                      >
                        {formatPercent(item.completionRate)}
                      </span>
                    </td>
                    <td className="py-3 pr-3 text-right font-mono text-slate-600">
                      {item.runCount}
                    </td>
                    <td className="py-3 pr-3">
                      <div className="flex items-center gap-2">
                        <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-slate-100">
                          <div
                            className="h-full rounded-full bg-indigo-500"
                            style={{ width: `${execWidth}%` }}
                          />
                        </div>
                        <span className="w-16 shrink-0 text-right font-mono text-[11px] text-slate-700">
                          {formatDuration(item.totalExecSeconds)}
                        </span>
                      </div>
                    </td>
                    <td className="py-3 pr-3 text-right font-mono text-slate-600">
                      {item.avgExecSeconds > 0
                        ? formatDuration(item.avgExecSeconds)
                        : "—"}
                    </td>
                    {toolItem ? (
                      <td className="py-3 text-right font-mono text-[11px] text-slate-600">
                        <div>{formatCompactTokens(toolItem.totalTokens)}</div>
                        <div className="text-[10px] text-slate-400">
                          {formatUsd(toolItem.totalCostUsd)}
                        </div>
                      </td>
                    ) : null}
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
