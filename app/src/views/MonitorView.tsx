import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  AlertTriangle,
  BarChart3,
  CheckCircle2,
  Loader2,
  PenLine,
  RefreshCw,
  RotateCcw,
  ServerCog,
  XCircle,
} from "lucide-react";
import { api } from "../lib/api";
import type {
  Bootstrap,
  QuotaLog,
  ToastTone,
  ToolProbe,
  ToolQuota,
} from "../lib/types";
import {
  cn,
  errText,
  formatNumber,
  formatUsd,
  levelColor,
  QUOTA_TYPE_LABEL,
} from "../lib/utils";
import {
  EmptyState,
  ProgressBar,
  SecondaryButton,
  SectionCard,
} from "../components/ui";

interface Props {
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
}

function usageSourceLabel(source: string): string {
  // 升级前的历史记录没有 usage_source 字段，落库为空串：
  // 既不能当作 JSON 也不能当作「文本」解析结果，单独标为「历史」避免误读。
  if (!source) return "历史";
  if (source === "unavailable") return "未取到";
  if (source === "not_applicable") return "不适用";
  if (source === "manual") return "手动校准";
  return source === "json" ? "JSON" : "文本";
}

/** 探测结果里的实际唤起方式，避免把「经 CLI 唤起」误显示成桌面应用已安装 */
function launcherLabel(probe: ToolProbe): string {
  if (!probe.found) return probe.mode === "cli" ? "CLI" : "桌面";
  if (probe.launcher === "app") return "应用包";
  if (probe.launcher === "path") return "文件路径";
  if (probe.launcher === "cli") {
    return probe.mode === "desktop" ? "经 CLI 唤起" : "CLI";
  }
  return probe.mode === "cli" ? "CLI" : "桌面";
}

/** 流水中显示工具名称而不是配置键；mcp 是外部客户端接管，不是真实工具 */
function toolDisplayName(toolKey: string, names: Map<string, string>): string {
  if (toolKey === "mcp") return "外部接管（MCP）";
  return names.get(toolKey) ?? toolKey;
}

export default function MonitorView({ notify }: Props) {
  const [probes, setProbes] = useState<ToolProbe[]>([]);
  const [quotas, setQuotas] = useState<ToolQuota[]>([]);
  const [logs, setLogs] = useState<QuotaLog[]>([]);
  const [probing, setProbing] = useState(false);
  const [loading, setLoading] = useState(true);
  const [calibrating, setCalibrating] = useState("");
  const [calInput, setCalInput] = useState("");
  const [calOutput, setCalOutput] = useState("");
  const [calCost, setCalCost] = useState("");
  const [savingCal, setSavingCal] = useState(false);

  const loadQuotas = useCallback(async () => {
    try {
      const [quotaData, logData] = await Promise.all([
        api.getQuotaOverview(),
        api.listQuotaLogs(120),
      ]);
      setQuotas(quotaData);
      setLogs(logData);
    } catch (error) {
      notify(`读取额度数据失败：${errText(error)}`, "error");
    } finally {
      setLoading(false);
    }
  }, [notify]);

  const refreshProbes = useCallback(async () => {
    setProbing(true);
    try {
      setProbes(await api.probeTools());
    } catch (error) {
      notify(`探测 AI 工具失败：${errText(error)}`, "error");
    } finally {
      setProbing(false);
    }
  }, [notify]);

  useEffect(() => {
    void loadQuotas();
    void refreshProbes();
  }, [loadQuotas, refreshProbes]);

  useEffect(() => {
    const subscriptions = [
      listen("tasks-changed", () => void loadQuotas()),
      listen("task-updated", () => void loadQuotas()),
    ];
    return () => {
      subscriptions.forEach((p) => p.then((unlisten) => unlisten()));
    };
  }, [loadQuotas]);

  const resetOne = async (toolKey: string, name: string) => {
    if (!window.confirm(`确定重置「${name}」的额度统计吗？历史流水会被清空。`)) return;
    try {
      await api.resetQuota(toolKey);
      await loadQuotas();
      notify(`${name} 的额度统计已重置`, "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const startCalibrate = (toolKey: string) => {
    setCalibrating(toolKey);
    setCalInput("");
    setCalOutput("");
    setCalCost("");
  };

  const submitCalibrate = async (quota: ToolQuota) => {
    const input = Number(calInput) || 0;
    const output = Number(calOutput) || 0;
    const cost = Number(calCost) || 0;
    if (input === 0 && output === 0 && cost === 0) {
      notify("请至少填写一项校准数值", "error");
      return;
    }
    setSavingCal(true);
    try {
      const data = await api.adjustQuotaUsage(quota.key, input, output, cost);
      setQuotas(data);
      await loadQuotas();
      setCalibrating("");
      notify(`已为「${quota.name}」写入人工校准流水`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingCal(false);
    }
  };

  const resetAll = async () => {
    if (!window.confirm("确定重置所有工具的额度统计吗？")) return;
    try {
      await api.resetQuota(null);
      await loadQuotas();
      notify("全部额度统计已重置", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const onlineCount = probes.filter((probe) => probe.found).length;
  const toolNames = new Map<string, string>();
  probes.forEach((probe) => toolNames.set(probe.key, probe.name));
  quotas.forEach((quota) => toolNames.set(quota.key, quota.name));

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-start justify-between gap-4 border-b border-slate-200 bg-white/85 px-8 py-6 backdrop-blur">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-slate-900">
            额度与工具监控
          </h1>
          <p className="mt-1 text-xs text-slate-500">
            探测本机 AI 工具可用性，聚合调用次数、Token 与费用，超限时及时切换工具
          </p>
        </div>
        <div className="flex items-center gap-2">
          <SecondaryButton onClick={() => void refreshProbes()} disabled={probing}>
            {probing ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <RefreshCw size={14} />
            )}
            刷新探测
          </SecondaryButton>
          <SecondaryButton onClick={() => void resetAll()}>
            <RotateCcw size={14} /> 重置全部统计
          </SecondaryButton>
        </div>
      </header>

      <div className="flex-1 space-y-5 overflow-y-auto px-8 py-6">
        <SectionCard
          title="本机 AI 工具"
          description={`已检测到 ${onlineCount} / ${probes.length} 个可用工具`}
          actions={
            <span className="flex items-center gap-1.5 text-[11px] text-slate-400">
              <ServerCog size={13} /> 按 PATH 与应用目录探测
            </span>
          }
        >
          <div className="grid grid-cols-2 gap-3 xl:grid-cols-3">
            {probes.map((probe) => (
              <div
                key={probe.key}
                className={cn(
                  "rounded-xl border p-4 transition",
                  probe.found
                    ? "border-slate-200 bg-white"
                    : "border-slate-100 bg-slate-50/70",
                )}
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5">
                      {probe.found ? (
                        <CheckCircle2 size={14} className="text-emerald-500" />
                      ) : (
                        <XCircle size={14} className="text-slate-300" />
                      )}
                      <p className="truncate text-xs font-medium text-slate-800">
                        {probe.name}
                      </p>
                    </div>
                    <p className="mt-1 font-mono text-[10px] text-slate-400">
                      {probe.executable} · {launcherLabel(probe)}
                    </p>
                  </div>
                  <span
                    className={cn(
                      "shrink-0 rounded-md px-1.5 py-0.5 text-[10px]",
                      probe.found
                        ? "bg-emerald-50 text-emerald-600"
                        : "bg-slate-100 text-slate-400",
                    )}
                  >
                    {probe.found ? "可用" : "未安装"}
                  </span>
                </div>
                <p
                  className="mt-2 truncate text-[10.5px] text-slate-500"
                  title={probe.path ?? probe.version ?? ""}
                >
                  {probe.found
                    ? probe.version ?? probe.path ?? "已检测到（版本未知）"
                    : `未探测到${probe.mode === "desktop" ? "应用包或可执行文件" : "可执行文件"}`}
                </p>
              </div>
            ))}
            {probes.length === 0 ? (
              <p className="col-span-2 py-6 text-center text-xs text-slate-400 xl:col-span-3">
                {probing ? "正在探测本机工具…" : "暂无工具配置"}
              </p>
            ) : null}
          </div>
        </SectionCard>

        <SectionCard
          title="额度使用情况"
          description="数据来自派发任务写入的 quota_logs 流水，不含在终端手动运行工具"
          actions={
            <span className="flex items-center gap-1.5 text-[11px] text-slate-400">
              <BarChart3 size={13} /> 近 5 小时 / 今日 / 本月
            </span>
          }
        >
          {loading ? (
            <div className="flex justify-center py-10 text-slate-400">
              <Loader2 className="animate-spin" size={20} />
            </div>
          ) : quotas.length === 0 ? (
            <p className="py-6 text-center text-xs text-slate-400">暂无工具配置</p>
          ) : (
            <div className="grid grid-cols-1 gap-3 xl:grid-cols-2">
              {quotas.map((quota) => {
                const color = levelColor(quota.level);
                return (
                  <div
                    key={quota.key}
                    className="rounded-xl border border-slate-200 p-4"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div>
                        <div className="flex items-center gap-1.5">
                          <p className="text-xs font-semibold text-slate-800">{quota.name}</p>
                          <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500">
                            {quota.mode === "cli" ? "CLI" : "桌面"}
                          </span>
                        </div>
                        <p className="mt-0.5 text-[10.5px] text-slate-400">
                          {quota.quotaType
                            ? QUOTA_TYPE_LABEL[quota.quotaType] ?? quota.quotaType
                            : "未设置额度规则"}
                          <span className="ml-1.5 text-slate-400/80">
                            {quota.quotaType
                              ? `· 用量${quota.usageAggregate === "sum" ? "逐条累加" : "取末尾累计值"}`
                              : "· 仅统计派发次数与用量"}
                          </span>
                        </p>
                      </div>
                      <div className="flex items-center gap-1.5">
                        {!quota.quotaType ? (
                          <span className="rounded-md bg-slate-100 px-1.5 py-0.5 text-[10px] font-medium text-slate-500 ring-1 ring-inset ring-slate-200">
                            未设额度
                          </span>
                        ) : quota.level === "exceeded" ? (
                          <span className="rounded-md bg-rose-50 px-1.5 py-0.5 text-[10px] font-medium text-rose-600 ring-1 ring-inset ring-rose-200">
                            已超限
                          </span>
                        ) : quota.level === "warn" ? (
                          <span className="rounded-md bg-amber-50 px-1.5 py-0.5 text-[10px] font-medium text-amber-600 ring-1 ring-inset ring-amber-200">
                            接近上限
                          </span>
                        ) : (
                          <span className="rounded-md bg-emerald-50 px-1.5 py-0.5 text-[10px] font-medium text-emerald-600 ring-1 ring-inset ring-emerald-200">
                            正常
                          </span>
                        )}
                        <button
                          onClick={() =>
                            calibrating === quota.key
                              ? setCalibrating("")
                              : startCalibrate(quota.key)
                          }
                          title="人工校准用量"
                          className={cn(
                            "rounded-md p-1 transition hover:bg-slate-100 hover:text-slate-500",
                            calibrating === quota.key
                              ? "bg-indigo-50 text-indigo-500"
                              : "text-slate-300",
                          )}
                        >
                          <PenLine size={12} />
                        </button>
                        <button
                          onClick={() => void resetOne(quota.key, quota.name)}
                          title="重置该工具统计"
                          className="rounded-md p-1 text-slate-300 transition hover:bg-slate-100 hover:text-slate-500"
                        >
                          <RotateCcw size={12} />
                        </button>
                      </div>
                    </div>

                    {quota.quotaType ? (
                      <>
                        <div className="mt-3 flex items-center gap-2">
                          <ProgressBar
                            value={Math.min(100, quota.ratio * 100)}
                            color={color.bar}
                            height="h-2"
                          />
                          <span className={cn("w-12 text-right text-[10.5px] font-medium", color.text)}>
                            {Math.round(quota.ratio * 100)}%
                          </span>
                        </div>
                        <p className="mt-1.5 text-[10.5px] text-slate-400">{quota.message}</p>
                      </>
                    ) : (
                      <p className="mt-3 text-[10.5px] text-slate-400">{quota.message}</p>
                    )}
                    {quota.unknownLogsMonth > 0 ? (
                      <p className="mt-1.5 rounded-md bg-amber-50 px-2 py-1 text-[10.5px] leading-4 text-amber-700">
                        本月有 {quota.unknownLogsMonth} 次执行未取到用量数据（该 CLI
                        未输出结构化 token/cost），Token 与费用仅供参考。
                      </p>
                    ) : null}
                    {calibrating === quota.key ? (
                      <div className="mt-2 rounded-lg border border-indigo-200 bg-indigo-50/60 p-2.5">
                        <p className="mb-2 text-[10.5px] text-slate-500">
                          人工校准：将作为一条「手动校准」流水计入本月统计
                        </p>
                        <div className="grid grid-cols-3 gap-2">
                          <input
                            type="number"
                            min={0}
                            value={calInput}
                            onChange={(event) => setCalInput(event.target.value)}
                            placeholder="输入 Token"
                            className="rounded-md border border-slate-200 bg-white px-2 py-1 text-[11px] text-slate-700"
                          />
                          <input
                            type="number"
                            min={0}
                            value={calOutput}
                            onChange={(event) => setCalOutput(event.target.value)}
                            placeholder="输出 Token"
                            className="rounded-md border border-slate-200 bg-white px-2 py-1 text-[11px] text-slate-700"
                          />
                          <input
                            type="number"
                            min={0}
                            step="0.01"
                            value={calCost}
                            onChange={(event) => setCalCost(event.target.value)}
                            placeholder="费用 USD"
                            className="rounded-md border border-slate-200 bg-white px-2 py-1 text-[11px] text-slate-700"
                          />
                        </div>
                        <div className="mt-2 flex justify-end gap-2">
                          <button
                            onClick={() => setCalibrating("")}
                            className="rounded-md px-2 py-1 text-[10.5px] text-slate-500 hover:bg-white"
                          >
                            取消
                          </button>
                          <button
                            onClick={() => void submitCalibrate(quota)}
                            disabled={savingCal}
                            className="rounded-md bg-indigo-600 px-2.5 py-1 text-[10.5px] font-medium text-white hover:bg-indigo-500 disabled:opacity-60"
                          >
                            {savingCal ? "写入中…" : "写入校准"}
                          </button>
                        </div>
                      </div>
                    ) : null}

                    <div className="mt-3 grid grid-cols-4 gap-2 rounded-lg bg-slate-50 px-3 py-2 text-center">
                      <div>
                        <p className="text-[10px] text-slate-400">近 5 小时</p>
                        <p className="text-xs font-semibold text-slate-700">
                          {formatNumber(quota.calls5h)}
                        </p>
                      </div>
                      <div>
                        <p className="text-[10px] text-slate-400">今日调用</p>
                        <p className="text-xs font-semibold text-slate-700">
                          {formatNumber(quota.callsToday)}
                        </p>
                      </div>
                      <div>
                        <p className="text-[10px] text-slate-400">本月调用</p>
                        <p className="text-xs font-semibold text-slate-700">
                          {formatNumber(quota.callsMonth)}
                        </p>
                      </div>
                      <div>
                        <p className="text-[10px] text-slate-400">本月费用</p>
                        <p className="text-xs font-semibold text-slate-700">
                          {formatUsd(quota.costMonth)}
                        </p>
                      </div>
                    </div>
                    <div className="mt-2 flex flex-wrap items-center justify-between gap-1 text-[10px] text-slate-400">
                      <span title="本月 Token = 输入 + 输出（含缓存命中）">
                        本月 Token：输入 {formatNumber(quota.inputTokensMonth)} · 输出{" "}
                        {formatNumber(quota.outputTokensMonth)}
                      </span>
                      <span>
                        {quota.lastLogAt ? `最近记录 ${quota.lastLogAt}` : "暂无执行流水"}
                      </span>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </SectionCard>

        <SectionCard
          title="消耗流水"
          description="最近 120 条派发执行记录，可用于核对用量与费用"
          actions={
            <span className="flex items-center gap-1.5 text-[11px] text-slate-400">
              <Activity size={13} /> {logs.length} 条
            </span>
          }
        >
          {logs.length === 0 ? (
            <EmptyState
              icon={<AlertTriangle size={20} />}
              title="还没有消耗记录"
              description="派发一次任务后，执行结束会自动写入 Token 与费用流水。"
            />
          ) : (
            <div className="max-h-80 overflow-auto rounded-xl border border-slate-200">
              <table className="w-full min-w-[820px] text-left text-xs">
                <thead className="sticky top-0 bg-slate-50 text-[10.5px] uppercase tracking-wide text-slate-400">
                  <tr>
                    <th className="px-3 py-2 font-medium">时间</th>
                    <th className="px-3 py-2 font-medium">工具</th>
                    <th className="px-3 py-2 font-medium">任务</th>
                    <th className="px-3 py-2 text-right font-medium">执行次数</th>
                    <th className="px-3 py-2 text-right font-medium">输入 Token</th>
                    <th className="px-3 py-2 text-right font-medium">输出 Token</th>
                    <th className="px-3 py-2 text-right font-medium">用量来源</th>
                    <th className="px-3 py-2 text-right font-medium">预估费用</th>
                  </tr>
                </thead>
                <tbody>
                  {logs.map((log) => (
                    <tr key={log.id} className="border-t border-slate-100">
                      <td className="whitespace-nowrap px-3 py-2 text-slate-500">
                        {log.recordedAt}
                      </td>
                      <td
                        className="px-3 py-2 font-medium text-slate-700"
                        title={log.toolKey}
                      >
                        {toolDisplayName(log.toolKey, toolNames)}
                      </td>
                      <td className="px-3 py-2 font-mono text-[10.5px] text-slate-400">
                        {log.taskId ? log.taskId.slice(0, 8) : "—"}
                      </td>
                      <td className="px-3 py-2 text-right text-slate-600">
                        {log.requestCount}
                      </td>
                      <td className="px-3 py-2 text-right text-slate-600">
                        {formatNumber(log.inputTokens)}
                      </td>
                      <td className="px-3 py-2 text-right text-slate-600">
                        {formatNumber(log.outputTokens)}
                      </td>
                      <td className="px-3 py-2 text-right">
                        {log.usageSource === "unavailable" ? (
                          <span className="rounded bg-amber-50 px-1.5 py-0.5 text-[10px] text-amber-600 ring-1 ring-inset ring-amber-200">
                            未取到
                          </span>
                        ) : log.usageSource === "manual" ? (
                          <span className="rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] text-indigo-600 ring-1 ring-inset ring-indigo-200">
                            手动校准
                          </span>
                        ) : log.usageSource === "not_applicable" ? (
                          <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500 ring-1 ring-inset ring-slate-200">
                            不适用
                          </span>
                        ) : (
                          <span className="text-[10.5px] text-slate-400">
                            {usageSourceLabel(log.usageSource)}
                          </span>
                        )}
                      </td>
                      <td className="px-3 py-2 text-right text-slate-600">
                        {log.usageSource === "unavailable" ||
                        log.usageSource === "not_applicable"
                          ? "—"
                          : formatUsd(log.estimatedCostUsd)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </SectionCard>
      </div>
    </div>
  );
}
