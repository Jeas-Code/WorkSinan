import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Activity,
  ArrowDownToLine,
  ArrowUpFromLine,
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  Cpu,
  Download,
  Globe,
  Loader2,
  Network,
  Pause,
  Play,
  Power,
  Radio,
  RefreshCw,
  Save,
  Search,
  Settings2,
  Shield,
  Sparkles,
  Square,
  Trash2,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  GatewayConfig,
  GatewayRoute,
  ToastTone,
  TrafficGatewayOverview,
  TrafficOverview,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import {
  EmptyState,
  PrimaryButton,
  SecondaryButton,
  SectionCard,
} from "../../components/ui";
import {
  buildGatewayEnvSnippet,
  buildWebIngestEndpoint,
  clientTypeBadgeMeta,
  filterGatewayLogs,
  filterTrafficLogs,
  formatBytes,
  formatCacheHitRate,
  formatCompactTokens,
  formatDurationMs,
  matchActiveModelForTool,
  routeBadgeMeta,
  type ClientTypeFilter,
  type GatewaySourceFilter,
  type RouteFilter,
} from "./trafficUtils";

interface TrafficMonitorSectionProps {
  notify: (message: string, tone?: ToastTone) => void;
}

type LogTab = "api_gateway" | "sockets";

const POLL_INTERVAL_MS = 3000;

export function TrafficMonitorSection({ notify }: TrafficMonitorSectionProps) {
  const [data, setData] = useState<TrafficOverview | null>(null);
  const [gateway, setGateway] = useState<TrafficGatewayOverview | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [autoRefresh, setAutoRefresh] = useState(true);
  const [activeTab, setActiveTab] = useState<LogTab>("api_gateway");

  // 底层 Socket 筛选状态
  const [selectedTool, setSelectedTool] = useState<string | null>(null);
  const [routeFilter, setRouteFilter] = useState<RouteFilter>("all");
  const [activeOnly, setActiveOnly] = useState(false);
  const [keyword, setKeyword] = useState("");

  // API 网关日志筛选状态
  const [gwAppFilter, setGwAppFilter] = useState<string | null>(null);
  const [gwSourceFilter, setGwSourceFilter] =
    useState<GatewaySourceFilter>("all");
  const [gwClientTypeFilter, setGwClientTypeFilter] =
    useState<ClientTypeFilter>("all");
  const [gwModelFilter, setGwModelFilter] = useState<string | null>(null);
  const [gwKeyword, setGwKeyword] = useState("");

  // 网关配置面板与操作状态
  const [configOpen, setConfigOpen] = useState(false);
  const [draftConfig, setDraftConfig] = useState<GatewayConfig | null>(null);
  const [gatewayBusy, setGatewayBusy] = useState(false);
  const [scanningCli, setScanningCli] = useState(false);
  const [savingConfig, setSavingConfig] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const fetchAll = useCallback(
    async (silent = false) => {
      if (!silent) setRefreshing(true);
      try {
        const [snapshot, gwOverview] = await Promise.all([
          api.getTrafficMonitor(),
          api.getTrafficGatewayOverview(),
        ]);
        setData(snapshot);
        setGateway(gwOverview);
        setDraftConfig((prev) => prev ?? gwOverview.config);
      } catch (error) {
        if (!silent) {
          notify(`采集流量监控数据失败：${errText(error)}`, "error");
        }
      } finally {
        setLoading(false);
        if (!silent) setRefreshing(false);
      }
    },
    [notify],
  );

  useEffect(() => {
    void fetchAll(false);
  }, [fetchAll]);

  useEffect(() => {
    if (!autoRefresh) return;
    const timer = window.setInterval(() => {
      void fetchAll(true);
    }, POLL_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [autoRefresh, fetchAll]);

  const toggleGateway = async () => {
    if (!gateway) return;
    setGatewayBusy(true);
    try {
      const next = gateway.status.running
        ? await api.stopTrafficGateway()
        : await api.startTrafficGateway();
      setGateway(next);
      setDraftConfig(next.config);
      if (next.status.error) {
        notify(next.status.error, "error");
      } else {
        notify(
          next.status.running
            ? `本地 API 流量转发网关已启动：${next.status.baseUrl}`
            : "本地 API 流量转发网关已停止",
          "success",
        );
      }
    } catch (error) {
      notify(`切换流量网关状态失败：${errText(error)}`, "error");
    } finally {
      setGatewayBusy(false);
    }
  };

  const handleScanLocalCli = async () => {
    setScanningCli(true);
    try {
      const next = await api.scanLocalCliConfigs();
      setGateway(next);
      setDraftConfig(next.config);
      const count = next.discovery.importedCount;
      if (count > 0) {
        notify(
          `已从本机 CLI 配置同步 ${count} 条上游路由与默认模型（绝不保存 API Key）`,
          "success",
        );
      } else {
        notify(
          "已扫描 ~/.claude / ~/.codex / ~/.gemini，暂未发现新增自定义上游路由",
          "info",
        );
      }
    } catch (error) {
      notify(`扫描本机 CLI 配置失败：${errText(error)}`, "error");
    } finally {
      setScanningCli(false);
    }
  };

  const handleSaveConfig = async () => {
    if (!draftConfig) return;
    setSavingConfig(true);
    try {
      const next = await api.saveTrafficGatewayConfig(draftConfig);
      setGateway(next);
      setDraftConfig(next.config);
      notify("已保存本地流量转发网关配置", "success");
    } catch (error) {
      notify(`保存网关配置失败：${errText(error)}`, "error");
    } finally {
      setSavingConfig(false);
    }
  };

  const updateRouteField = (
    idx: number,
    patch: Partial<GatewayRoute>,
  ) => {
    setDraftConfig((prev) => {
      if (!prev) return prev;
      const routes = prev.routes.map((r, i) =>
        i === idx ? { ...r, ...patch } : r,
      );
      return { ...prev, routes };
    });
  };

  const copyText = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(key);
      notify("已复制到剪贴板", "success");
      window.setTimeout(() => {
        setCopiedKey((curr) => (curr === key ? null : curr));
      }, 1800);
    } catch {
      notify("复制失败，请手动选中复制", "error");
    }
  };

  const clearLogs = async () => {
    try {
      if (activeTab === "api_gateway") {
        const next = await api.clearGatewayLogs();
        setGateway(next);
        notify("已清空本地网关与 Web 端实时请求日志", "success");
      } else {
        await api.clearTrafficLogs();
        await fetchAll(true);
        notify("已清空底层网络连接日志缓冲", "success");
      }
    } catch (error) {
      notify(`清空日志失败：${errText(error)}`, "error");
    }
  };

  const filteredSocketLogs = useMemo(() => {
    if (!data) return [];
    return filterTrafficLogs(data.logs, {
      toolKey: selectedTool,
      route: routeFilter,
      activeOnly,
      keyword,
    });
  }, [data, selectedTool, routeFilter, activeOnly, keyword]);

  const filteredGatewayLogs = useMemo(() => {
    if (!gateway) return [];
    return filterGatewayLogs(gateway.logs, {
      appKey: gwAppFilter,
      source: gwSourceFilter,
      clientType: gwClientTypeFilter,
      model: gwModelFilter,
      keyword: gwKeyword,
    });
  }, [
    gateway,
    gwAppFilter,
    gwSourceFilter,
    gwClientTypeFilter,
    gwModelFilter,
    gwKeyword,
  ]);

  const gatewayKpis = useMemo(() => {
    const logs = filteredGatewayLogs;
    const models = new Set<string>();
    let input = 0;
    let output = 0;
    let cacheRead = 0;
    let totalBytes = 0;
    let totalCost = 0;
    let hasCost = false;
    for (const l of logs) {
      if (l.model && l.model !== "unknown") models.add(l.model);
      input += l.inputTokens;
      output += l.outputTokens;
      cacheRead += l.cacheReadTokens;
      totalBytes += l.totalBytes;
      if (typeof l.costUsd === "number") {
        totalCost += l.costUsd;
        hasCost = true;
      }
    }
    return {
      requestCount: logs.length,
      modelCount: models.size,
      totalTokens: input + output + cacheRead,
      inputTokens: input,
      outputTokens: output,
      cacheReadTokens: cacheRead,
      cacheHitRate: formatCacheHitRate(input, cacheRead),
      totalBytes,
      totalCost: hasCost ? totalCost : null,
    };
  }, [filteredGatewayLogs]);

  const distinctApps = useMemo(() => {
    if (!gateway) return [];
    const map = new Map<string, string>();
    for (const l of gateway.logs) {
      map.set(l.appKey, l.appName);
    }
    return Array.from(map.entries());
  }, [gateway]);

  const distinctModels = useMemo(() => {
    if (!gateway) return [];
    const set = new Set<string>();
    for (const l of gateway.logs) {
      if (l.model && l.model !== "unknown") set.add(l.model);
    }
    return Array.from(set).sort();
  }, [gateway]);

  const nonLoopbackIps = useMemo(() => {
    if (!data) return [];
    return data.localIps.filter((item) => !item.isLoopback);
  }, [data]);

  const summary = data?.summary;
  const activeModels = gateway?.activeModels ?? [];

  return (
    <SectionCard
      title="流量监控"
      description="内置本地 API 转发网关（精确捕获每个 AI 工具调用的模型、流量、Token 与延迟）+ 实时底层网络连接监控"
      actions={
        <div className="flex flex-wrap items-center gap-2">
          {data?.sampledAt ? (
            <span className="text-[11px] text-slate-400">
              更新于 {data.sampledAt.slice(11)}
            </span>
          ) : null}
          <SecondaryButton
            onClick={() => setAutoRefresh((v) => !v)}
            title={autoRefresh ? "暂停 3 秒自动刷新" : "开启 3 秒自动刷新"}
          >
            {autoRefresh ? (
              <>
                <Pause size={13} className="text-emerald-600" />
                <span>自动刷新中</span>
              </>
            ) : (
              <>
                <Play size={13} className="text-slate-500" />
                <span>已暂停</span>
              </>
            )}
          </SecondaryButton>
          <SecondaryButton
            onClick={() => void fetchAll(false)}
            disabled={refreshing}
          >
            {refreshing ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <RefreshCw size={13} />
            )}
            刷新
          </SecondaryButton>
          <SecondaryButton
            onClick={() => void clearLogs()}
            title="清空当前视图的内存日志缓冲"
          >
            <Trash2 size={13} />
            清空日志
          </SecondaryButton>
        </div>
      }
    >
      {/* 1. 本地 API 转发网关 & 本机多源采集控制条 */}
      {gateway ? (
        <div className="mb-4 rounded-xl border border-indigo-200/80 bg-gradient-to-r from-indigo-50/70 via-white to-slate-50/80 p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <span
                  className={cn(
                    "inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-medium",
                    gateway.status.running
                      ? "bg-emerald-50 text-emerald-700 ring-1 ring-inset ring-emerald-200"
                      : "bg-slate-100 text-slate-600 ring-1 ring-inset ring-slate-200",
                  )}
                >
                  <span
                    className={cn(
                      "h-1.5 w-1.5 rounded-full",
                      gateway.status.running
                        ? "animate-pulse bg-emerald-500"
                        : "bg-slate-400",
                    )}
                  />
                  {gateway.status.running ? "本地网关运行中" : "本地网关未启动"}
                </span>
                <code className="rounded bg-white px-2 py-0.5 font-mono text-[11px] text-indigo-700 ring-1 ring-inset ring-indigo-200/70">
                  {gateway.status.baseUrl}
                </code>
                {gateway.discovery.sessionSources.length > 0 ? (
                  <span className="inline-flex items-center gap-1 rounded-full bg-violet-50 px-2 py-0.5 text-[10.5px] font-medium text-violet-700 ring-1 ring-inset ring-violet-200">
                    <Sparkles size={11} />
                    本机原生会话：{gateway.discovery.sessionSources.join(" / ")} ·{" "}
                    {gateway.discovery.sessionLogCount} 条
                  </span>
                ) : null}
              </div>
              {gateway.status.error ? (
                <p className="mt-1.5 text-[11px] text-rose-600">
                  {gateway.status.error}
                </p>
              ) : (
                <p className="mt-1.5 text-[11px] text-slate-500">
                  WorkSinan 独立全栈监听：本地网关透传（CLI / SDK）+ 原生会话采集 + 浏览器 Web 端上报（Gemini Web / AI Studio / ChatGPT / Claude / DeepSeek）+ 底层 Socket 实时连接，绝不落盘 API Key 或对话内容。
                </p>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {gateway.status.running ? (
                <SecondaryButton
                  onClick={() => void toggleGateway()}
                  disabled={gatewayBusy}
                >
                  {gatewayBusy ? (
                    <Loader2 size={13} className="animate-spin" />
                  ) : (
                    <Square size={12} className="text-rose-500" />
                  )}
                  停止网关
                </SecondaryButton>
              ) : (
                <PrimaryButton
                  onClick={() => void toggleGateway()}
                  disabled={gatewayBusy}
                >
                  {gatewayBusy ? (
                    <Loader2 size={13} className="animate-spin" />
                  ) : (
                    <Power size={13} />
                  )}
                  启动网关
                </PrimaryButton>
              )}
              <SecondaryButton
                onClick={() => void handleScanLocalCli()}
                disabled={scanningCli}
                title="只读扫描本机 ~/.claude / ~/.codex / ~/.gemini 配置文件，同步上游地址与默认模型"
              >
                {scanningCli ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Download size={13} />
                )}
                扫描本机 CLI 配置
              </SecondaryButton>
              <SecondaryButton
                onClick={() => {
                  setDraftConfig(gateway.config);
                  setConfigOpen((v) => !v);
                }}
              >
                <Settings2 size={13} />
                路由与接入
                {configOpen ? (
                  <ChevronUp size={13} />
                ) : (
                  <ChevronDown size={13} />
                )}
              </SecondaryButton>
            </div>
          </div>

          {/* 折叠：网关端口、原生会话开关、各 AI 工具上游路由与 Web 端采集端点 */}
          {configOpen && draftConfig ? (
            <div className="mt-3.5 space-y-3 border-t border-indigo-100 pt-3.5 text-xs">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-4">
                  <label className="flex items-center gap-1.5 text-slate-600">
                    <span>监听端口</span>
                    <input
                      type="number"
                      min={1024}
                      max={65535}
                      value={draftConfig.port}
                      onChange={(e) =>
                        setDraftConfig({
                          ...draftConfig,
                          port: Number(e.target.value) || 18766,
                        })
                      }
                      className="w-24 rounded-lg border border-slate-200 bg-white px-2 py-1 font-mono text-xs text-slate-800 outline-none focus:border-indigo-400"
                    />
                  </label>
                  <label className="flex cursor-pointer items-center gap-1.5 text-slate-600">
                    <input
                      type="checkbox"
                      checked={draftConfig.autoStart}
                      onChange={(e) =>
                        setDraftConfig({
                          ...draftConfig,
                          autoStart: e.target.checked,
                        })
                      }
                      className="rounded border-slate-300 text-indigo-600"
                    />
                    <span>随 WorkSinan 启动自动开启网关</span>
                  </label>
                  <label className="flex cursor-pointer items-center gap-1.5 text-slate-600">
                    <input
                      type="checkbox"
                      checked={draftConfig.scanLocalSessions}
                      onChange={(e) =>
                        setDraftConfig({
                          ...draftConfig,
                          scanLocalSessions: e.target.checked,
                        })
                      }
                      className="rounded border-slate-300 text-indigo-600"
                    />
                    <span>自动采集本机 CLI 原生会话日志</span>
                  </label>
                </div>
                <PrimaryButton
                  onClick={() => void handleSaveConfig()}
                  disabled={savingConfig}
                >
                  {savingConfig ? (
                    <Loader2 size={13} className="animate-spin" />
                  ) : (
                    <Save size={13} />
                  )}
                  保存网关配置
                </PrimaryButton>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-sky-200/80 bg-sky-50/50 px-3 py-2 text-[11.5px]">
                <div className="min-w-0 flex-1 text-slate-600">
                  <span className="font-medium text-sky-800">
                    Web 端采集接口（Gemini Web / AI Studio / ChatGPT / Claude / DeepSeek）：
                  </span>
                  <code className="ml-1 rounded bg-white px-1.5 py-0.5 font-mono text-[10.5px] text-sky-700 ring-1 ring-inset ring-sky-200">
                    POST {buildWebIngestEndpoint(gateway.status.baseUrl)}
                  </code>
                  <span className="ml-2 text-[10.5px] text-slate-500">
                    仅接受本机与白名单 AI 站点 Origin，底层 Socket 监控同时自动识别浏览器中的 Gemini Web / ChatGPT / Claude 连接。
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() =>
                    void copyText(
                      "web-ingest-endpoint",
                      buildWebIngestEndpoint(gateway.status.baseUrl),
                    )
                  }
                  className="inline-flex shrink-0 items-center gap-1 rounded-md border border-sky-200 bg-white px-2 py-1 text-[11px] font-medium text-sky-700 hover:bg-sky-50"
                >
                  {copiedKey === "web-ingest-endpoint" ? (
                    <Check size={11} className="text-emerald-600" />
                  ) : (
                    <Copy size={11} />
                  )}
                  复制接口地址
                </button>
              </div>

              <div className="overflow-x-auto rounded-lg border border-slate-200 bg-white">
                <table className="w-full min-w-[780px] text-left text-[11.5px]">
                  <thead className="bg-slate-50 text-[10.5px] text-slate-400">
                    <tr>
                      <th className="px-2.5 py-2 font-medium">启用</th>
                      <th className="px-2.5 py-2 font-medium">AI 工具</th>
                      <th className="px-2.5 py-2 font-medium">供应商 / 来源</th>
                      <th className="px-2.5 py-2 font-medium">上游转发地址 (Upstream)</th>
                      <th className="px-2.5 py-2 font-medium">工具接入命令（点击复制）</th>
                    </tr>
                  </thead>
                  <tbody>
                    {draftConfig.routes.map((route, idx) => {
                      const snippet = buildGatewayEnvSnippet(
                        `http://${draftConfig.host}:${draftConfig.port}`,
                        route,
                      );
                      const copyId = `snippet-${route.appKey}`;
                      return (
                        <tr
                          key={route.appKey}
                          className="border-t border-slate-100"
                        >
                          <td className="px-2.5 py-2">
                            <input
                              type="checkbox"
                              checked={route.enabled}
                              onChange={(e) =>
                                updateRouteField(idx, {
                                  enabled: e.target.checked,
                                })
                              }
                              className="rounded border-slate-300 text-indigo-600"
                            />
                          </td>
                          <td className="whitespace-nowrap px-2.5 py-2">
                            <div className="font-medium text-slate-800">
                              {route.appName}
                            </div>
                            <div className="font-mono text-[10px] text-slate-400">
                              /proxy/{route.appKey}
                            </div>
                          </td>
                          <td className="px-2.5 py-2">
                            <input
                              type="text"
                              value={route.providerName}
                              onChange={(e) =>
                                updateRouteField(idx, {
                                  providerName: e.target.value,
                                })
                              }
                              className="w-32 rounded border border-slate-200 px-2 py-1 text-[11px] text-slate-700 outline-none focus:border-indigo-400"
                            />
                            {route.source === "cli_config" ? (
                              <span className="ml-1.5 rounded bg-sky-50 px-1.5 py-0.5 text-[9.5px] text-sky-600">
                                本地配置
                              </span>
                            ) : null}
                          </td>
                          <td className="px-2.5 py-2">
                            <input
                              type="text"
                              value={route.upstreamUrl}
                              onChange={(e) =>
                                updateRouteField(idx, {
                                  upstreamUrl: e.target.value,
                                })
                              }
                              className="w-full min-w-[220px] rounded border border-slate-200 px-2 py-1 font-mono text-[11px] text-slate-700 outline-none focus:border-indigo-400"
                            />
                          </td>
                          <td className="px-2.5 py-2">
                            <button
                              type="button"
                              onClick={() => void copyText(copyId, snippet)}
                              className="inline-flex max-w-[300px] items-center gap-1.5 rounded border border-slate-200 bg-slate-50 px-2 py-1 font-mono text-[10.5px] text-slate-600 transition hover:border-indigo-300 hover:bg-indigo-50/60 hover:text-indigo-700"
                              title={snippet}
                            >
                              {copiedKey === copyId ? (
                                <Check
                                  size={11}
                                  className="shrink-0 text-emerald-600"
                                />
                              ) : (
                                <Copy size={11} className="shrink-0" />
                              )}
                              <span className="truncate">{snippet}</span>
                            </button>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </div>
          ) : null}
        </div>
      ) : null}

      {/* 2. 本机网卡 IP 与代理环境状态栏 */}
      {data ? (
        <div className="mb-4 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-200/80 bg-slate-50/80 px-3.5 py-2.5 text-[11.5px]">
          <div className="flex flex-wrap items-center gap-2 text-slate-600">
            <span className="inline-flex items-center gap-1 font-medium text-slate-700">
              <Network size={13} className="text-indigo-500" />
              本机 IP
            </span>
            {nonLoopbackIps.length > 0 ? (
              nonLoopbackIps.map((iface) => (
                <span
                  key={`${iface.name}-${iface.ip}`}
                  className={cn(
                    "inline-flex items-center gap-1 rounded-md px-2 py-0.5 font-mono text-[10.5px]",
                    iface.isTun
                      ? "bg-violet-50 text-violet-700 ring-1 ring-inset ring-violet-200"
                      : "bg-white text-slate-700 ring-1 ring-inset ring-slate-200",
                  )}
                >
                  <span>{iface.name}</span>
                  <span className="text-slate-400">·</span>
                  <span>{iface.ip}</span>
                  {iface.isTun ? (
                    <span className="text-[9.5px] font-sans font-medium text-violet-600">
                      TUN
                    </span>
                  ) : null}
                </span>
              ))
            ) : (
              <span className="text-slate-400">未检测到外部网卡</span>
            )}
          </div>
          <div className="flex items-center gap-1.5 text-slate-600">
            <Shield
              size={13}
              className={
                data.systemProxy.enabled || data.systemProxy.tunDetected
                  ? "text-amber-500"
                  : "text-emerald-500"
              }
            />
            <span className="font-medium text-slate-700">网络出口：</span>
            <span className="text-slate-600">{data.systemProxy.summary}</span>
          </div>
        </div>
      ) : null}

      {/* 3. 当前运行中的 AI 工具卡片（含当前调用模型标签） */}
      {data && data.tools.length > 0 ? (
        <div className="mb-4">
          <div className="mb-2 flex items-center justify-between">
            <span className="text-xs font-medium text-slate-700">
              运行中的 AI 工具（展示实时模型与网络状态）
            </span>
            {selectedTool ? (
              <button
                type="button"
                onClick={() => setSelectedTool(null)}
                className="text-[11px] text-indigo-600 hover:underline"
              >
                查看全部工具
              </button>
            ) : null}
          </div>
          <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2 xl:grid-cols-3">
            {data.tools.map((tool) => {
              const active = selectedTool === tool.toolKey;
              const modelHint = matchActiveModelForTool(
                tool.toolKey,
                tool.toolName,
                activeModels,
              );
              return (
                <button
                  key={tool.toolKey}
                  type="button"
                  onClick={() => {
                    setSelectedTool((prev) =>
                      prev === tool.toolKey ? null : tool.toolKey,
                    );
                    if (activeTab === "sockets") return;
                    if (modelHint) {
                      setGwAppFilter((prev) =>
                        prev === modelHint.appKey ? null : modelHint.appKey,
                      );
                    }
                  }}
                  className={cn(
                    "rounded-xl border p-3 text-left transition",
                    active
                      ? "border-indigo-400 bg-indigo-50/60 ring-1 ring-indigo-200"
                      : "border-slate-200 bg-white hover:border-slate-300",
                  )}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <span className="h-2 w-2 shrink-0 rounded-full bg-emerald-500" />
                        <span className="truncate text-xs font-semibold text-slate-800">
                          {tool.toolName}
                        </span>
                        <span
                          className={cn(
                            "shrink-0 rounded px-1.5 py-0.2 text-[9.5px] font-medium",
                            clientTypeBadgeMeta(tool.mode).className,
                          )}
                        >
                          {clientTypeBadgeMeta(tool.mode).label}
                        </span>
                      </div>
                      <p className="mt-0.5 truncate font-mono text-[10px] text-slate-400">
                        PID: {tool.pids.slice(0, 4).join(", ")}
                        {tool.pids.length > 4 ? ` +${tool.pids.length - 4}` : ""}
                      </p>
                    </div>
                    <span className="shrink-0 rounded-md bg-slate-100 px-1.5 py-0.5 text-[10px] font-medium text-slate-600">
                      {tool.activeConnections} 连接
                    </span>
                  </div>

                  {/* 当前调用模型徽章 */}
                  <div className="mt-2 flex items-center gap-1.5">
                    <Cpu size={11} className="shrink-0 text-indigo-500" />
                    {modelHint ? (
                      <span
                        className="inline-flex max-w-full items-center gap-1 truncate rounded-md bg-indigo-50 px-1.5 py-0.5 font-mono text-[10.5px] font-medium text-indigo-700 ring-1 ring-inset ring-indigo-200/80"
                        title={`来源：${modelHint.providerName} · ${modelHint.lastSeenAt}`}
                      >
                        <span className="truncate">{modelHint.model}</span>
                      </span>
                    ) : (
                      <span className="text-[10.5px] text-slate-400">
                        接入本地网关后可精确显示模型
                      </span>
                    )}
                  </div>

                  <div className="mt-2 flex flex-wrap items-center justify-between gap-2 text-[10.5px]">
                    <span className="font-medium text-slate-700">
                      {data.summary.bytesAvailable
                        ? `总 ${formatBytes(tool.totalBytes)} (↓${formatBytes(tool.bytesIn)} ↑${formatBytes(tool.bytesOut)})`
                        : "字节统计不可用"}
                    </span>
                    <span className="flex items-center gap-1.5 text-[10px]">
                      {tool.proxyConnections > 0 ? (
                        <span className="rounded bg-amber-50 px-1.5 py-0.5 text-amber-700">
                          代理 {tool.proxyConnections}
                        </span>
                      ) : null}
                      {tool.directConnections > 0 ? (
                        <span className="rounded bg-emerald-50 px-1.5 py-0.5 text-emerald-700">
                          直连 {tool.directConnections}
                        </span>
                      ) : null}
                    </span>
                  </div>
                  {tool.topSites.length > 0 ? (
                    <p
                      className="mt-1.5 truncate text-[10px] text-slate-400"
                      title={tool.topSites.join(" · ")}
                    >
                      站点：{tool.topSites.join(" · ")}
                    </p>
                  ) : null}
                </button>
              );
            })}
          </div>
        </div>
      ) : null}

      {/* 4. 双 Tab 切换：API 请求日志（精确模型） vs 实时网络连接（底层 Socket） */}
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2 border-b border-slate-200 pb-2">
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={() => setActiveTab("api_gateway")}
            className={cn(
              "inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition",
              activeTab === "api_gateway"
                ? "bg-indigo-600 text-white shadow-sm"
                : "bg-slate-100 text-slate-600 hover:bg-slate-200/80",
            )}
          >
            <Activity size={13} />
            <span>API 请求日志（精确模型）</span>
            <span
              className={cn(
                "rounded-full px-1.5 py-0.2 text-[10px]",
                activeTab === "api_gateway"
                  ? "bg-white/20 text-white"
                  : "bg-white text-slate-500",
              )}
            >
              {gateway?.logs.length ?? 0}
            </span>
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("sockets")}
            className={cn(
              "inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition",
              activeTab === "sockets"
                ? "bg-indigo-600 text-white shadow-sm"
                : "bg-slate-100 text-slate-600 hover:bg-slate-200/80",
            )}
          >
            <Globe size={13} />
            <span>实时网络连接（底层 Socket）</span>
            <span
              className={cn(
                "rounded-full px-1.5 py-0.2 text-[10px]",
                activeTab === "sockets"
                  ? "bg-white/20 text-white"
                  : "bg-white text-slate-500",
              )}
            >
              {summary?.activeConnectionCount ?? 0}
            </span>
          </button>
        </div>
      </div>

      {/* Tab 1: API 请求日志（精确模型） */}
      {activeTab === "api_gateway" ? (
        <div>
          {/* 顶部 KPI 汇总条 */}
          <div className="mb-3 grid grid-cols-2 gap-3 xl:grid-cols-4">
            <div className="rounded-xl border border-slate-200/80 bg-white p-3">
              <div className="text-[11px] text-slate-400">总请求数 / 活跃模型</div>
              <p className="mt-1 text-base font-semibold text-slate-900">
                {gatewayKpis.requestCount}
                <span className="ml-1.5 text-xs font-normal text-slate-400">
                  次 · {gatewayKpis.modelCount} 个模型
                </span>
              </p>
              {gatewayKpis.totalCost !== null ? (
                <p className="mt-0.5 text-[10.5px] text-slate-400">
                  估算成本 ${gatewayKpis.totalCost.toFixed(4)}
                </p>
              ) : null}
            </div>
            <div className="rounded-xl border border-slate-200/80 bg-white p-3">
              <div className="text-[11px] text-slate-400">消耗 Tokens</div>
              <p className="mt-1 text-base font-semibold text-slate-900">
                {formatCompactTokens(gatewayKpis.totalTokens)}
              </p>
              <p className="mt-0.5 text-[10.5px] text-slate-400">
                输入 {formatCompactTokens(gatewayKpis.inputTokens)} · 输出{" "}
                {formatCompactTokens(gatewayKpis.outputTokens)}
              </p>
            </div>
            <div className="rounded-xl border border-slate-200/80 bg-white p-3">
              <div className="text-[11px] text-slate-400">缓存命中率</div>
              <p className="mt-1 text-base font-semibold text-emerald-700">
                {gatewayKpis.cacheHitRate}
              </p>
              <p className="mt-0.5 text-[10.5px] text-slate-400">
                命中 {formatCompactTokens(gatewayKpis.cacheReadTokens)} tokens
              </p>
            </div>
            <div className="rounded-xl border border-slate-200/80 bg-white p-3">
              <div className="text-[11px] text-slate-400">网关 / Web 采集流量</div>
              <p className="mt-1 text-base font-semibold text-slate-900">
                {formatBytes(gatewayKpis.totalBytes)}
              </p>
              <p className="mt-0.5 text-[10.5px] text-slate-400">
                含请求体与 SSE 流式响应字节
              </p>
            </div>
          </div>

          {/* 网关日志筛选栏 */}
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              {(
                [
                  { key: "all", label: "全部来源" },
                  { key: "gateway", label: "本地网关" },
                  { key: "session_log", label: "本机原生会话" },
                  { key: "web_ingest", label: "Web 端采集" },
                ] as const
              ).map((item) => (
                <button
                  key={item.key}
                  type="button"
                  onClick={() => setGwSourceFilter(item.key)}
                  className={cn(
                    "rounded-lg px-2.5 py-1 text-[11px] font-medium transition",
                    gwSourceFilter === item.key
                      ? "bg-indigo-600 text-white"
                      : "bg-slate-100 text-slate-600 hover:bg-slate-200/80",
                  )}
                >
                  {item.label}
                </button>
              ))}

              <select
                value={gwClientTypeFilter}
                onChange={(e) =>
                  setGwClientTypeFilter(e.target.value as ClientTypeFilter)
                }
                className="rounded-lg border border-slate-200 bg-white px-2 py-1 text-[11px] text-slate-600 outline-none focus:border-indigo-400"
              >
                <option value="all">全部终端</option>
                <option value="cli">CLI</option>
                <option value="desktop">桌面端</option>
                <option value="web">Web 端</option>
              </select>

              {distinctApps.length > 0 ? (
                <select
                  value={gwAppFilter ?? ""}
                  onChange={(e) => setGwAppFilter(e.target.value || null)}
                  className="rounded-lg border border-slate-200 bg-white px-2 py-1 text-[11px] text-slate-600 outline-none focus:border-indigo-400"
                >
                  <option value="">全部应用</option>
                  {distinctApps.map(([k, name]) => (
                    <option key={k} value={k}>
                      {name}
                    </option>
                  ))}
                </select>
              ) : null}

              {distinctModels.length > 0 ? (
                <select
                  value={gwModelFilter ?? ""}
                  onChange={(e) => setGwModelFilter(e.target.value || null)}
                  className="rounded-lg border border-slate-200 bg-white px-2 py-1 font-mono text-[11px] text-slate-600 outline-none focus:border-indigo-400"
                >
                  <option value="">全部模型</option>
                  {distinctModels.map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
                </select>
              ) : null}
            </div>

            <div className="relative w-full sm:w-64">
              <Search
                size={13}
                className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-400"
              />
              <input
                type="text"
                value={gwKeyword}
                onChange={(e) => setGwKeyword(e.target.value)}
                placeholder="搜索模型名、应用、供应商或站点…"
                className="w-full rounded-lg border border-slate-200 bg-white py-1.5 pl-8 pr-3 text-xs text-slate-700 outline-none transition placeholder:text-slate-400 focus:border-indigo-400 focus:ring-2 focus:ring-indigo-100"
              />
            </div>
          </div>

          {loading && !gateway ? (
            <div className="flex items-center justify-center py-12 text-xs text-slate-400">
              <Loader2 size={15} className="mr-2 animate-spin" />
              正在加载 API 流量日志…
            </div>
          ) : filteredGatewayLogs.length === 0 ? (
            <EmptyState
              icon={<Cpu size={20} />}
              title="暂无 API 模型请求日志"
              description="点击上方「启动网关」并将 Claude Code / Codex / Gemini CLI 的 BASE_URL 指向本地网关，或通过 POST /ingest/web 上报 Gemini Web / ChatGPT / Claude 浏览器请求元数据；本机原生 CLI 会话也会自动采集。"
            />
          ) : (
            <div className="max-h-[420px] overflow-auto rounded-xl border border-slate-200">
              <table className="w-full min-w-[1120px] text-left text-xs">
                <thead className="sticky top-0 z-10 bg-slate-50 text-[10.5px] uppercase tracking-wide text-slate-400">
                  <tr>
                    <th className="px-3 py-2 font-medium">时间</th>
                    <th className="px-3 py-2 font-medium">应用 / 终端</th>
                    <th className="px-3 py-2 font-medium">供应商 / 来源</th>
                    <th className="px-3 py-2 font-medium">调用模型</th>
                    <th className="px-3 py-2 font-medium">请求站点</th>
                    <th className="px-3 py-2 font-medium">本机 IP / 路由</th>
                    <th className="px-3 py-2 text-right font-medium">流量大小</th>
                    <th className="px-3 py-2 text-right font-medium">Tokens / 缓存</th>
                    <th className="px-3 py-2 text-right font-medium">首字 / 速度</th>
                    <th className="px-3 py-2 text-right font-medium">状态</th>
                  </tr>
                </thead>
                <tbody>
                  {filteredGatewayLogs.map((log) => {
                    const badge = routeBadgeMeta(log.routeType);
                    const clientBadge = clientTypeBadgeMeta(
                      log.clientType || "cli",
                    );
                    const ok = log.statusCode >= 200 && log.statusCode < 300;
                    const hitRate = formatCacheHitRate(
                      log.inputTokens,
                      log.cacheReadTokens,
                    );
                    const sourceLabel =
                      log.source === "session_log"
                        ? "本机原生会话"
                        : log.source === "web_ingest"
                          ? "Web 端采集"
                          : "WorkSinan 网关";
                    return (
                      <tr
                        key={log.id}
                        className="border-t border-slate-100 transition hover:bg-slate-50/70"
                      >
                        <td className="whitespace-nowrap px-3 py-2 font-mono text-[11px] text-slate-500">
                          {log.recordedAt.slice(11)}
                        </td>
                        <td className="whitespace-nowrap px-3 py-2">
                          <div className="flex items-center gap-1.5">
                            <span className="font-medium text-slate-800">
                              {log.appName}
                            </span>
                            <span
                              className={cn(
                                "inline-flex rounded px-1.5 py-0.2 text-[9.5px] font-medium",
                                clientBadge.className,
                              )}
                            >
                              {clientBadge.label}
                            </span>
                          </div>
                          <div className="text-[10px] text-slate-400">
                            {sourceLabel}
                          </div>
                        </td>
                        <td className="px-3 py-2 text-slate-600">
                          <div className="max-w-[130px] truncate" title={log.providerName}>
                            {log.providerName}
                          </div>
                          {typeof log.costUsd === "number" ? (
                            <div className="font-mono text-[10px] text-slate-400">
                              ${log.costUsd.toFixed(4)}
                            </div>
                          ) : null}
                        </td>
                        <td className="px-3 py-2">
                          <span className="inline-flex items-center rounded-md bg-indigo-50 px-2 py-0.5 font-mono text-[11px] font-semibold text-indigo-700 ring-1 ring-inset ring-indigo-200/80">
                            {log.model}
                          </span>
                        </td>
                        <td className="px-3 py-2">
                          <div
                            className="max-w-[180px] truncate font-medium text-slate-700"
                            title={log.upstreamUrl || log.upstreamHost}
                          >
                            {log.upstreamHost}
                          </div>
                          <div
                            className="max-w-[180px] truncate font-mono text-[10px] text-slate-400"
                            title={log.requestPath}
                          >
                            {log.method} {log.requestPath}
                          </div>
                        </td>
                        <td className="px-3 py-2">
                          <div className="flex items-center gap-1.5">
                            <span
                              className={cn(
                                "inline-flex rounded px-1.5 py-0.5 text-[10px] font-medium",
                                badge.className,
                              )}
                            >
                              {badge.label}
                            </span>
                            <span className="font-mono text-[10.5px] text-slate-500">
                              {log.clientIp}
                            </span>
                          </div>
                          <div
                            className="mt-0.5 max-w-[160px] truncate text-[10px] text-slate-400"
                            title={log.routeDetail}
                          >
                            {log.routeDetail}
                          </div>
                        </td>
                        <td className="whitespace-nowrap px-3 py-2 text-right">
                          {log.totalBytes > 0 ? (
                            <>
                              <div className="font-medium text-slate-800">
                                {formatBytes(log.totalBytes)}
                              </div>
                              <div className="font-mono text-[10px] text-slate-400">
                                ↑{formatBytes(log.requestBytes)} ↓
                                {formatBytes(log.responseBytes)}
                              </div>
                            </>
                          ) : (
                            <span className="text-slate-400">—</span>
                          )}
                        </td>
                        <td className="whitespace-nowrap px-3 py-2 text-right">
                          <div className="font-mono text-[11px] text-slate-700">
                            入 {formatCompactTokens(log.inputTokens)} · 出{" "}
                            {formatCompactTokens(log.outputTokens)}
                          </div>
                          <div className="text-[10px] text-slate-400">
                            {log.cacheReadTokens > 0
                              ? `缓存 ${formatCompactTokens(log.cacheReadTokens)} (${hitRate})`
                              : "无缓存命中"}
                          </div>
                        </td>
                        <td className="whitespace-nowrap px-3 py-2 text-right font-mono text-[11px]">
                          <div className="text-slate-700">
                            {formatDurationMs(log.ttftMs)}
                          </div>
                          <div className="text-[10px] text-slate-400">
                            {log.tokensPerSec
                              ? `≈${log.tokensPerSec} tok/s`
                              : formatDurationMs(log.durationMs)}
                          </div>
                        </td>
                        <td className="whitespace-nowrap px-3 py-2 text-right">
                          <span
                            className={cn(
                              "rounded px-1.5 py-0.5 font-mono text-[10.5px] font-medium",
                              ok
                                ? "bg-emerald-50 text-emerald-700"
                                : "bg-rose-50 text-rose-700",
                            )}
                            title={log.error ?? undefined}
                          >
                            {log.statusCode}
                          </span>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      ) : (
        /* Tab 2: 实时网络连接（底层 Socket） */
        <div>
          {/* 底层 Socket 4 项核心指标 */}
          <div className="mb-3 grid grid-cols-2 gap-3 xl:grid-cols-4">
            <div className="rounded-xl border border-slate-200/80 bg-white p-3">
              <div className="flex items-center justify-between text-[11px] text-slate-400">
                <span>运行中 AI 工具</span>
                <Radio size={13} className="text-emerald-500" />
              </div>
              <p className="mt-1 text-base font-semibold text-slate-900">
                {summary?.runningToolCount ?? 0}
                <span className="ml-1 text-xs font-normal text-slate-400">个</span>
              </p>
            </div>
            <div className="rounded-xl border border-slate-200/80 bg-white p-3">
              <div className="flex items-center justify-between text-[11px] text-slate-400">
                <span>活跃请求连接</span>
                <Globe size={13} className="text-indigo-500" />
              </div>
              <p className="mt-1 text-base font-semibold text-slate-900">
                {summary?.activeConnectionCount ?? 0}
                <span className="ml-1 text-xs font-normal text-slate-400">
                  / 日志 {data?.logs.length ?? 0} 条
                </span>
              </p>
            </div>
            <div className="rounded-xl border border-slate-200/80 bg-white p-3">
              <div className="flex items-center justify-between text-[11px] text-slate-400">
                <span>活跃连接累计流量</span>
                <ArrowDownToLine size={13} className="text-sky-500" />
              </div>
              <p className="mt-1 text-base font-semibold text-slate-900">
                {summary?.bytesAvailable
                  ? formatBytes(summary.totalBytes)
                  : "—"}
              </p>
              {summary?.bytesAvailable ? (
                <p className="mt-0.5 flex items-center gap-2 text-[10.5px] text-slate-400">
                  <span className="inline-flex items-center gap-0.5 text-sky-600">
                    <ArrowDownToLine size={10} />
                    {formatBytes(summary.totalBytesIn)}
                  </span>
                  <span className="inline-flex items-center gap-0.5 text-indigo-600">
                    <ArrowUpFromLine size={10} />
                    {formatBytes(summary.totalBytesOut)}
                  </span>
                </p>
              ) : null}
            </div>
            <div className="rounded-xl border border-slate-200/80 bg-white p-3">
              <div className="flex items-center justify-between text-[11px] text-slate-400">
                <span>代理 / 直连分布</span>
                <Shield size={13} className="text-amber-500" />
              </div>
              <div className="mt-1 flex items-baseline gap-2 text-sm font-semibold">
                <span className="text-amber-600">
                  代理 {summary?.proxyConnectionCount ?? 0}
                </span>
                <span className="text-slate-300">·</span>
                <span className="text-emerald-600">
                  直连 {summary?.directConnectionCount ?? 0}
                </span>
                <span className="text-slate-300">·</span>
                <span className="text-slate-500">
                  回环 {summary?.localConnectionCount ?? 0}
                </span>
              </div>
            </div>
          </div>

          {/* 底层 Socket 筛选栏 */}
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              {(
                [
                  { key: "all", label: "全部路由" },
                  { key: "proxy", label: "走代理" },
                  { key: "direct", label: "直连" },
                  { key: "local", label: "本机回环" },
                ] as const
              ).map((item) => (
                <button
                  key={item.key}
                  type="button"
                  onClick={() => setRouteFilter(item.key)}
                  className={cn(
                    "rounded-lg px-2.5 py-1 text-[11px] font-medium transition",
                    routeFilter === item.key
                      ? "bg-indigo-600 text-white"
                      : "bg-slate-100 text-slate-600 hover:bg-slate-200/80",
                  )}
                >
                  {item.label}
                </button>
              ))}
              <button
                type="button"
                onClick={() => setActiveOnly((v) => !v)}
                className={cn(
                  "ml-1 rounded-lg border px-2.5 py-1 text-[11px] font-medium transition",
                  activeOnly
                    ? "border-emerald-300 bg-emerald-50 text-emerald-700"
                    : "border-slate-200 bg-white text-slate-500 hover:bg-slate-50",
                )}
              >
                仅看活跃连接
              </button>
            </div>

            <div className="relative w-full sm:w-64">
              <Search
                size={13}
                className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-400"
              />
              <input
                type="text"
                value={keyword}
                onChange={(e) => setKeyword(e.target.value)}
                placeholder="搜索站点、IP、工具或进程名…"
                className="w-full rounded-lg border border-slate-200 bg-white py-1.5 pl-8 pr-3 text-xs text-slate-700 outline-none transition placeholder:text-slate-400 focus:border-indigo-400 focus:ring-2 focus:ring-indigo-100"
              />
            </div>
          </div>

          {loading && !data ? (
            <div className="flex items-center justify-center py-12 text-xs text-slate-400">
              <Loader2 size={15} className="mr-2 animate-spin" />
              正在采集运行中 AI 工具的网络流量…
            </div>
          ) : filteredSocketLogs.length === 0 ? (
            <EmptyState
              icon={<Network size={20} />}
              title={
                data && data.logs.length > 0
                  ? "当前筛选条件下暂无匹配的连接日志"
                  : "暂未检测到运行中的 AI 工具网络请求"
              }
              description={
                data && data.logs.length > 0
                  ? "可以切换路由筛选、关闭「仅看活跃连接」或清空搜索词查看全部记录。"
                  : "启动任意 AI 工具并发起请求后，此处将实时展示底层 TCP/UDP 连接详情。"
              }
            />
          ) : (
            <div className="max-h-96 overflow-auto rounded-xl border border-slate-200">
              <table className="w-full min-w-[980px] text-left text-xs">
                <thead className="sticky top-0 z-10 bg-slate-50 text-[10.5px] uppercase tracking-wide text-slate-400">
                  <tr>
                    <th className="px-3 py-2 font-medium">时间</th>
                    <th className="px-3 py-2 font-medium">AI 工具 / 进程</th>
                    <th className="px-3 py-2 font-medium">请求站点</th>
                    <th className="px-3 py-2 font-medium">本机请求 IP</th>
                    <th className="px-3 py-2 font-medium">代理 / 直连</th>
                    <th className="px-3 py-2 text-right font-medium">消耗流量</th>
                    <th className="px-3 py-2 text-right font-medium">连接状态</th>
                  </tr>
                </thead>
                <tbody>
                  {filteredSocketLogs.map((log) => {
                    const badge = routeBadgeMeta(log.routeType);
                    return (
                      <tr
                        key={log.id}
                        className={cn(
                          "border-t border-slate-100 transition hover:bg-slate-50/70",
                          !log.active && "opacity-65",
                        )}
                      >
                        <td className="whitespace-nowrap px-3 py-2 text-slate-500">
                          <div className="flex items-center gap-1.5">
                            <span
                              className={cn(
                                "h-1.5 w-1.5 shrink-0 rounded-full",
                                log.active ? "bg-emerald-500" : "bg-slate-300",
                              )}
                              title={log.active ? "活跃连接" : "已结束"}
                            />
                            <span className="font-mono text-[11px]">
                              {log.recordedAt.slice(11)}
                            </span>
                          </div>
                        </td>

                        <td className="px-3 py-2">
                          <div className="font-medium text-slate-800">
                            {log.toolName}
                          </div>
                          <div
                            className="max-w-[180px] truncate font-mono text-[10px] text-slate-400"
                            title={`${log.processName} (PID ${log.pid})`}
                          >
                            {log.processName} · #{log.pid}
                          </div>
                        </td>

                        <td className="px-3 py-2">
                          <div className="flex items-center gap-1.5">
                            <span
                              className="max-w-[230px] truncate font-medium text-slate-800"
                              title={log.remoteHost}
                            >
                              {log.remoteHost}
                            </span>
                            {log.serviceLabel ? (
                              <span className="shrink-0 rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] font-medium text-indigo-600">
                                {log.serviceLabel}
                              </span>
                            ) : null}
                          </div>
                          <div className="font-mono text-[10px] text-slate-400">
                            {log.remoteIp}:{log.remotePort}
                          </div>
                        </td>

                        <td className="whitespace-nowrap px-3 py-2">
                          <div className="font-mono text-[11px] text-slate-700">
                            {log.localIp}:{log.localPort}
                          </div>
                          <div className="text-[10px] text-slate-400">
                            {log.protocol}
                          </div>
                        </td>

                        <td className="px-3 py-2">
                          <span
                            className={cn(
                              "inline-flex rounded px-1.5 py-0.5 text-[10px] font-medium",
                              badge.className,
                            )}
                          >
                            {badge.label}
                          </span>
                          <div
                            className="mt-0.5 max-w-[170px] truncate text-[10px] text-slate-400"
                            title={log.routeDetail}
                          >
                            {log.routeDetail}
                          </div>
                        </td>

                        <td className="whitespace-nowrap px-3 py-2 text-right">
                          {data?.summary.bytesAvailable ? (
                            <>
                              <div className="font-medium text-slate-800">
                                {formatBytes(log.totalBytes)}
                                {log.deltaBytes > 0 ? (
                                  <span className="ml-1 rounded bg-emerald-50 px-1 py-0.5 text-[9.5px] font-normal text-emerald-600">
                                    +{formatBytes(log.deltaBytes)}
                                  </span>
                                ) : null}
                              </div>
                              <div className="font-mono text-[10px] text-slate-400">
                                ↓{formatBytes(log.bytesIn)} ↑
                                {formatBytes(log.bytesOut)}
                              </div>
                            </>
                          ) : (
                            <span className="text-slate-400">—</span>
                          )}
                        </td>

                        <td className="whitespace-nowrap px-3 py-2 text-right">
                          <span
                            className={cn(
                              "rounded px-1.5 py-0.5 font-mono text-[10px]",
                              log.active
                                ? "bg-emerald-50 text-emerald-700"
                                : "bg-slate-100 text-slate-400",
                            )}
                          >
                            {log.active ? log.state : "CLOSED"}
                          </span>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      )}
    </SectionCard>
  );
}
