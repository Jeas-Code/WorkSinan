import { CheckCircle2, ServerCog, XCircle } from "lucide-react";
import type { ToolProbe } from "../../lib/types";
import { cn } from "../../lib/utils";
import { SectionCard } from "../../components/ui";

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

interface ToolProbesSectionProps {
  probes: ToolProbe[];
  probing: boolean;
}

export function ToolProbesSection({ probes, probing }: ToolProbesSectionProps) {
  const onlineCount = probes.filter((probe) => probe.found).length;

  return (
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
  );
}
