import { useCallback, useEffect, useMemo, useState } from "react";
import { Loader2, RefreshCw, RotateCcw } from "lucide-react";
import { api } from "../lib/api";
import { useTauriEvents } from "../lib/useTauriEvent";
import type {
  Bootstrap,
  QuotaLog,
  ToastTone,
  ToolProbe,
  ToolQuota,
} from "../lib/types";
import { errText } from "../lib/utils";
import { SecondaryButton } from "../components/ui";
import { useConfirm } from "../lib/confirm";
import { ToolProbesSection } from "./monitor/ToolProbesSection";
import { TrafficMonitorSection } from "./monitor/TrafficMonitorSection";
import { QuotaCardsSection } from "./monitor/QuotaCardsSection";
import { QuotaLogsSection } from "./monitor/QuotaLogsSection";

interface Props {
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
}

const QUOTA_REFRESH_EVENTS = ["tasks-changed", "task-updated"] as const;

export default function MonitorView({ notify }: Props) {
  const confirm = useConfirm();
  const [probes, setProbes] = useState<ToolProbe[]>([]);
  const [quotas, setQuotas] = useState<ToolQuota[]>([]);
  const [logs, setLogs] = useState<QuotaLog[]>([]);
  const [probing, setProbing] = useState(false);
  const [loading, setLoading] = useState(true);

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

  useTauriEvents(QUOTA_REFRESH_EVENTS, () => void loadQuotas(), { debounceMs: 200 });

  const resetAll = async () => {
    const ok = await confirm({
      title: "重置全部统计",
      message: "确定重置所有工具的额度统计吗？",
      danger: true,
    });
    if (!ok) return;
    try {
      await api.resetQuota(null);
      await loadQuotas();
      notify("全部额度统计已重置", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const toolNames = useMemo(() => {
    const map = new Map<string, string>();
    probes.forEach((probe) => map.set(probe.key, probe.name));
    quotas.forEach((quota) => map.set(quota.key, quota.name));
    return map;
  }, [probes, quotas]);

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-start justify-between gap-4 border-b border-slate-200 bg-white/85 px-8 py-6 backdrop-blur">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-slate-900">
            额度与工具监控
          </h1>
          <p className="mt-1 text-xs text-slate-500">
            探测本机 AI 工具可用性，实时监控运行中 AI 工具流量与代理路由，聚合调用次数、Token 与费用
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
        <ToolProbesSection probes={probes} probing={probing} />
        <TrafficMonitorSection notify={notify} />
        <QuotaCardsSection
          quotas={quotas}
          loading={loading}
          onQuotasChange={setQuotas}
          onReload={loadQuotas}
          notify={notify}
        />
        <QuotaLogsSection logs={logs} toolNames={toolNames} />
      </div>
    </div>
  );
}
