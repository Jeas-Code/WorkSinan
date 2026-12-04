import { Activity, AlertTriangle } from "lucide-react";
import type { QuotaLog } from "../../lib/types";
import { formatNumber, formatUsd } from "../../lib/utils";
import { EmptyState, SectionCard } from "../../components/ui";

function usageSourceLabel(source: string): string {
  // 升级前的历史记录没有 usage_source 字段，落库为空串：
  // 既不能当作 JSON 也不能当作「文本」解析结果，单独标为「历史」避免误读。
  if (!source) return "历史";
  if (source === "unavailable") return "未取到";
  if (source === "not_applicable") return "不适用";
  if (source === "manual") return "手动校准";
  return source === "json" ? "JSON" : "文本";
}

/** 流水中显示工具名称而不是配置键；mcp 是外部客户端接管，不是真实工具 */
function toolDisplayName(toolKey: string, names: Map<string, string>): string {
  if (toolKey === "mcp") return "外部接管（MCP）";
  return names.get(toolKey) ?? toolKey;
}

interface QuotaLogsSectionProps {
  logs: QuotaLog[];
  toolNames: Map<string, string>;
}

export function QuotaLogsSection({ logs, toolNames }: QuotaLogsSectionProps) {
  return (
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
  );
}
