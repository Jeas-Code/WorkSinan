import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Filter,
  Loader2,
  RefreshCw,
  RotateCcw,
  Search,
  X,
} from "lucide-react";
import { api } from "../lib/api";
import { useTauriEvents } from "../lib/useTauriEvent";
import type {
  Bootstrap,
  TaskBoardData,
  TaskBoardFilter,
  ToastTone,
} from "../lib/types";
import { cn, errText } from "../lib/utils";
import { SecondaryButton } from "../components/ui";
import { KpiGrid } from "./board/KpiGrid";
import { TrendAndStatusSection } from "./board/TrendAndStatusSection";
import { DimensionMatrixSection } from "./board/DimensionMatrixSection";
import { TaskDetailTable } from "./board/TaskDetailTable";
import { resolveDateRange } from "./board/helpers";
import type { DatePreset } from "./board/helpers";

interface Props {
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
}

const BOARD_REFRESH_EVENTS = ["tasks-changed", "task-updated"] as const;

const DATE_PRESETS: Array<{ key: DatePreset; label: string }> = [
  { key: "all", label: "全部时间" },
  { key: "7d", label: "近 7 天" },
  { key: "30d", label: "近 30 天" },
  { key: "month", label: "本月" },
  { key: "90d", label: "近 90 天" },
  { key: "custom", label: "自定义" },
];

export default function BoardView({ notify }: Props) {
  const [datePreset, setDatePreset] = useState<DatePreset>("30d");
  const [customFrom, setCustomFrom] = useState("");
  const [customTo, setCustomTo] = useState("");
  const [status, setStatus] = useState("all");
  const [toolKey, setToolKey] = useState("all");
  const [tag, setTag] = useState("all");
  const [workDir, setWorkDir] = useState("all");
  const [employeeId, setEmployeeId] = useState("all");
  const [source, setSource] = useState<"all" | "workbench" | "chat">("all");
  const [priority, setPriority] = useState<number | null>(null);
  const [keyword, setKeyword] = useState("");

  const [data, setData] = useState<TaskBoardData | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);

  const filter = useMemo<TaskBoardFilter>(() => {
    const range =
      datePreset === "custom"
        ? {
            dateFrom: customFrom.trim() || null,
            dateTo: customTo.trim() || null,
          }
        : resolveDateRange(datePreset);
    return {
      dateFrom: range.dateFrom,
      dateTo: range.dateTo,
      status: status !== "all" ? status : null,
      toolKey: toolKey !== "all" ? toolKey : null,
      tag: tag !== "all" ? tag : null,
      workDir: workDir !== "all" ? workDir : null,
      employeeId: employeeId !== "all" ? employeeId : null,
      source: source !== "all" ? source : null,
      priority,
      keyword: keyword.trim() || null,
    };
  }, [
    datePreset,
    customFrom,
    customTo,
    status,
    toolKey,
    tag,
    workDir,
    employeeId,
    source,
    priority,
    keyword,
  ]);

  const loadBoard = useCallback(
    async (silent = false) => {
      if (!silent) setRefreshing(true);
      try {
        const res = await api.getTaskBoard(filter);
        setData(res);
      } catch (error) {
        notify(`加载任务看板失败：${errText(error)}`, "error");
      } finally {
        setLoading(false);
        setRefreshing(false);
      }
    },
    [filter, notify],
  );

  useEffect(() => {
    void loadBoard();
  }, [loadBoard]);

  useTauriEvents(BOARD_REFRESH_EVENTS, () => void loadBoard(true), {
    debounceMs: 250,
  });

  const hasActiveFilters =
    datePreset !== "all" ||
    status !== "all" ||
    toolKey !== "all" ||
    tag !== "all" ||
    workDir !== "all" ||
    employeeId !== "all" ||
    source !== "all" ||
    priority != null ||
    keyword.trim() !== "";

  const resetFilters = () => {
    setDatePreset("all");
    setCustomFrom("");
    setCustomTo("");
    setStatus("all");
    setToolKey("all");
    setTag("all");
    setWorkDir("all");
    setEmployeeId("all");
    setSource("all");
    setPriority(null);
    setKeyword("");
  };

  const selectClass =
    "rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-xs text-slate-700 outline-none transition focus:border-indigo-400 focus:ring-2 focus:ring-indigo-100";

  return (
    <div className="flex h-full flex-col">
      <header className="flex flex-wrap items-start justify-between gap-4 border-b border-slate-200 bg-white/85 px-8 py-5 backdrop-blur">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-slate-900">
            任务看板
          </h1>
          <p className="mt-1 text-xs text-slate-500">
            多维度透视任务规模、分类分布、AI 工具投入、执行耗时与交付效率
          </p>
        </div>
        <div className="flex items-center gap-2">
          {hasActiveFilters ? (
            <SecondaryButton onClick={resetFilters}>
              <RotateCcw size={13} /> 重置筛选
            </SecondaryButton>
          ) : null}
          <SecondaryButton onClick={() => void loadBoard()} disabled={refreshing}>
            {refreshing ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <RefreshCw size={14} />
            )}
            刷新数据
          </SecondaryButton>
        </div>
      </header>

      {/* 多维筛选条 */}
      <div className="border-b border-slate-200 bg-white/60 px-8 py-3">
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="inline-flex items-center gap-1 rounded-xl bg-slate-100 p-1">
            {DATE_PRESETS.map((p) => (
              <button
                key={p.key}
                type="button"
                onClick={() => setDatePreset(p.key)}
                className={cn(
                  "rounded-lg px-2.5 py-1 text-[11px] font-medium transition",
                  datePreset === p.key
                    ? "bg-white text-slate-900 shadow-sm"
                    : "text-slate-500 hover:text-slate-700",
                )}
              >
                {p.label}
              </button>
            ))}
          </div>

          {datePreset === "custom" ? (
            <div className="flex items-center gap-1.5 text-xs text-slate-500">
              <input
                type="date"
                value={customFrom}
                onChange={(e) => setCustomFrom(e.target.value)}
                className={selectClass}
              />
              <span>至</span>
              <input
                type="date"
                value={customTo}
                onChange={(e) => setCustomTo(e.target.value)}
                className={selectClass}
              />
            </div>
          ) : null}

          <div className="ml-auto flex flex-wrap items-center gap-2">
            <div className="relative">
              <Search
                size={13}
                className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-400"
              />
              <input
                value={keyword}
                onChange={(e) => setKeyword(e.target.value)}
                placeholder="搜索任务 / 标签 / 工具…"
                className={cn(selectClass, "w-44 pl-7 pr-6")}
              />
              {keyword ? (
                <button
                  type="button"
                  onClick={() => setKeyword("")}
                  className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-600"
                >
                  <X size={12} />
                </button>
              ) : null}
            </div>

            <select
              value={status}
              onChange={(e) => setStatus(e.target.value)}
              className={selectClass}
              title="按状态筛选"
            >
              <option value="all">全部状态</option>
              <option value="done">已完成</option>
              <option value="waiting_review">待审核</option>
              <option value="running">执行中</option>
              <option value="todo">待办</option>
              <option value="failed">失败</option>
            </select>

            <select
              value={toolKey}
              onChange={(e) => setToolKey(e.target.value)}
              className={selectClass}
              title="按 AI 工具筛选"
            >
              <option value="all">全部 AI 工具</option>
              {data?.options.tools.map((opt) => (
                <option key={opt.key} value={opt.key}>
                  {opt.label} ({opt.count})
                </option>
              ))}
            </select>

            <select
              value={tag}
              onChange={(e) => setTag(e.target.value)}
              className={selectClass}
              title="按分类标签筛选"
            >
              <option value="all">全部标签</option>
              {data?.options.tags.map((opt) => (
                <option key={opt.key} value={opt.key}>
                  {opt.label} ({opt.count})
                </option>
              ))}
            </select>

            <select
              value={workDir}
              onChange={(e) => setWorkDir(e.target.value)}
              className={selectClass}
              title="按工作目录筛选"
            >
              <option value="all">全部工作目录</option>
              {data?.options.workDirs.map((opt) => (
                <option key={opt.key} value={opt.key}>
                  {opt.label} ({opt.count})
                </option>
              ))}
            </select>

            <select
              value={employeeId}
              onChange={(e) => setEmployeeId(e.target.value)}
              className={selectClass}
              title="按数字员工筛选"
            >
              <option value="all">全部数字员工</option>
              {data?.options.employees.map((opt) => (
                <option key={opt.key} value={opt.key}>
                  {opt.label} ({opt.count})
                </option>
              ))}
            </select>

            <select
              value={source}
              onChange={(e) =>
                setSource(e.target.value as "all" | "workbench" | "chat")
              }
              className={selectClass}
              title="按任务来源筛选"
            >
              <option value="all">全部来源</option>
              <option value="workbench">工作台任务</option>
              <option value="chat">群聊 @ 派发</option>
            </select>

            <select
              value={priority == null ? "all" : String(priority)}
              onChange={(e) =>
                setPriority(e.target.value === "all" ? null : Number(e.target.value))
              }
              className={selectClass}
              title="按优先级筛选"
            >
              <option value="all">全部优先级</option>
              <option value="2">紧急</option>
              <option value="1">高优先</option>
              <option value="0">普通</option>
            </select>
          </div>
        </div>

        {/* 激活的筛选条件提示 */}
        {(status !== "all" ||
          toolKey !== "all" ||
          tag !== "all" ||
          workDir !== "all" ||
          employeeId !== "all" ||
          source !== "all" ||
          priority != null) && (
          <div className="mt-2 flex flex-wrap items-center gap-1.5 text-[11px]">
            <span className="inline-flex items-center gap-1 text-slate-400">
              <Filter size={11} /> 已筛选：
            </span>
            {status !== "all" ? (
              <button
                type="button"
                onClick={() => setStatus("all")}
                className="inline-flex items-center gap-1 rounded-md bg-indigo-50 px-2 py-0.5 text-indigo-700 hover:bg-indigo-100"
              >
                状态: {status} <X size={10} />
              </button>
            ) : null}
            {toolKey !== "all" ? (
              <button
                type="button"
                onClick={() => setToolKey("all")}
                className="inline-flex items-center gap-1 rounded-md bg-indigo-50 px-2 py-0.5 text-indigo-700 hover:bg-indigo-100"
              >
                工具:{" "}
                {data?.options.tools.find((t) => t.key === toolKey)?.label ?? toolKey}{" "}
                <X size={10} />
              </button>
            ) : null}
            {tag !== "all" ? (
              <button
                type="button"
                onClick={() => setTag("all")}
                className="inline-flex items-center gap-1 rounded-md bg-indigo-50 px-2 py-0.5 text-indigo-700 hover:bg-indigo-100"
              >
                标签: {data?.options.tags.find((t) => t.key === tag)?.label ?? tag}{" "}
                <X size={10} />
              </button>
            ) : null}
            {workDir !== "all" ? (
              <button
                type="button"
                onClick={() => setWorkDir("all")}
                className="inline-flex items-center gap-1 rounded-md bg-indigo-50 px-2 py-0.5 text-indigo-700 hover:bg-indigo-100"
              >
                目录:{" "}
                {data?.options.workDirs.find((d) => d.key === workDir)?.label ?? workDir}{" "}
                <X size={10} />
              </button>
            ) : null}
            {employeeId !== "all" ? (
              <button
                type="button"
                onClick={() => setEmployeeId("all")}
                className="inline-flex items-center gap-1 rounded-md bg-indigo-50 px-2 py-0.5 text-indigo-700 hover:bg-indigo-100"
              >
                数字员工:{" "}
                {data?.options.employees.find((e) => e.key === employeeId)?.label ??
                  employeeId}{" "}
                <X size={10} />
              </button>
            ) : null}
            {source !== "all" ? (
              <button
                type="button"
                onClick={() => setSource("all")}
                className="inline-flex items-center gap-1 rounded-md bg-indigo-50 px-2 py-0.5 text-indigo-700 hover:bg-indigo-100"
              >
                来源: {source === "chat" ? "群聊 @ 派发" : "工作台任务"}{" "}
                <X size={10} />
              </button>
            ) : null}
            {priority != null ? (
              <button
                type="button"
                onClick={() => setPriority(null)}
                className="inline-flex items-center gap-1 rounded-md bg-indigo-50 px-2 py-0.5 text-indigo-700 hover:bg-indigo-100"
              >
                优先级: {priority === 2 ? "紧急" : priority === 1 ? "高优先" : "普通"}{" "}
                <X size={10} />
              </button>
            ) : null}
          </div>
        )}
      </div>

      <div className="flex-1 space-y-5 overflow-y-auto px-8 py-6">
        {loading && !data ? (
          <div className="flex h-48 items-center justify-center text-slate-400">
            <Loader2 size={22} className="animate-spin" />
          </div>
        ) : data ? (
          <>
            <KpiGrid summary={data.summary} />
            <TrendAndStatusSection
              dailyTrend={data.dailyTrend}
              byStatus={data.byStatus}
              byPriority={data.byPriority}
              totalTasks={data.summary.totalTasks}
              activeStatus={status}
              activePriority={priority}
              onSelectStatus={setStatus}
              onSelectPriority={setPriority}
            />
            <DimensionMatrixSection
              byTool={data.byTool}
              byTag={data.byTag}
              byWorkDir={data.byWorkDir}
              byEmployee={data.byEmployee}
              byPriority={data.byPriority}
              activeTool={toolKey}
              activeTag={tag}
              activeWorkDir={workDir}
              activeEmployee={employeeId}
              activePriority={priority}
              onSelectTool={setToolKey}
              onSelectTag={setTag}
              onSelectWorkDir={setWorkDir}
              onSelectEmployee={setEmployeeId}
              onSelectPriority={setPriority}
            />
            <TaskDetailTable tasks={data.tasks} />
          </>
        ) : null}
      </div>
    </div>
  );
}
