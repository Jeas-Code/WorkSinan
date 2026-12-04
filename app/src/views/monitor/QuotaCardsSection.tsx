import { useState } from "react";
import { BarChart3, Loader2, PenLine, RotateCcw } from "lucide-react";
import { api } from "../../lib/api";
import type { ToastTone, ToolQuota } from "../../lib/types";
import {
  cn,
  errText,
  formatNumber,
  formatUsd,
  levelColor,
  QUOTA_TYPE_LABEL,
} from "../../lib/utils";
import { ProgressBar, SectionCard } from "../../components/ui";
import { useConfirm } from "../../lib/confirm";

interface QuotaCardsSectionProps {
  quotas: ToolQuota[];
  loading: boolean;
  onQuotasChange: (next: ToolQuota[]) => void;
  onReload: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}

export function QuotaCardsSection({
  quotas,
  loading,
  onQuotasChange,
  onReload,
  notify,
}: QuotaCardsSectionProps) {
  const confirm = useConfirm();
  const [calibrating, setCalibrating] = useState("");
  const [calInput, setCalInput] = useState("");
  const [calOutput, setCalOutput] = useState("");
  const [calCost, setCalCost] = useState("");
  const [savingCal, setSavingCal] = useState(false);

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
      onQuotasChange(data);
      await onReload();
      setCalibrating("");
      notify(`已为「${quota.name}」写入人工校准流水`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingCal(false);
    }
  };

  const resetOne = async (toolKey: string, name: string) => {
    const ok = await confirm({
      title: "重置额度统计",
      message: `确定重置「${name}」的额度统计吗？历史流水会被清空。`,
      danger: true,
    });
    if (!ok) return;
    try {
      await api.resetQuota(toolKey);
      await onReload();
      notify(`${name} 的额度统计已重置`, "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  return (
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
  );
}
