import { useState } from "react";
import { Loader2, MonitorSmartphone, Sparkles } from "lucide-react";
import { api } from "../../lib/api";
import type { Bootstrap, ToastTone, ToolInfo } from "../../lib/types";
import { errText } from "../../lib/utils";
import { SectionCard, Toggle } from "../../components/ui";

interface Props {
  bootstrap: Bootstrap;
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}

const DELAY_OPTIONS = [
  { value: 800, label: "0.8 秒（应用已打开）" },
  { value: 1800, label: "1.8 秒（推荐默认）" },
  { value: 3000, label: "3.0 秒（冷启动较慢）" },
  { value: 5000, label: "5.0 秒（大型 IDE）" },
];

export function DesktopAutomationSection({
  bootstrap,
  refreshBootstrap,
  notify,
}: Props) {
  const desktopTools = bootstrap.tools.filter((tool) => tool.mode === "desktop");
  const [savingKey, setSavingKey] = useState<string | null>(null);

  if (desktopTools.length === 0) return null;

  const updateTool = async (
    tool: ToolInfo,
    patch: {
      autoPaste?: boolean;
      autoSubmit?: boolean;
      autoPasteDelayMs?: number;
      mcpShortPrompt?: boolean;
    },
  ) => {
    setSavingKey(tool.key);
    try {
      const nextAutoPaste = patch.autoPaste ?? Boolean(tool.autoPaste);
      const nextAutoSubmit = nextAutoPaste
        ? (patch.autoSubmit ?? Boolean(tool.autoSubmit))
        : false;
      const nextDelay = patch.autoPasteDelayMs ?? tool.autoPasteDelayMs ?? 1800;
      const nextShort = patch.mcpShortPrompt ?? Boolean(tool.mcpShortPrompt);
      await api.updateDesktopToolAutomation(
        tool.key,
        nextAutoPaste,
        nextAutoSubmit,
        nextDelay,
        nextShort,
      );
      await refreshBootstrap();
      notify(`已更新「${tool.name}」的桌面派发自动化配置`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingKey(null);
    }
  };

  return (
    <SectionCard
      title="桌面 AI 应用自动粘贴与 MCP 精简口令"
      description="派发桌面客户端时自动激活目标窗口并模拟粘贴（Cmd/Ctrl+V），免去手动切窗口粘贴；可选粘贴后自动回车发送"
      actions={
        <span className="inline-flex items-center gap-1 rounded-lg bg-indigo-50 px-2 py-1 text-[10px] font-medium text-indigo-700">
          <Sparkles size={11} /> macOS 需授予辅助功能权限
        </span>
      }
    >
      <div className="space-y-2.5">
        {desktopTools.map((tool) => {
          const busy = savingKey === tool.key;
          const autoPaste = Boolean(tool.autoPaste);
          const autoSubmit = Boolean(tool.autoSubmit);
          const mcpShortPrompt = Boolean(tool.mcpShortPrompt);
          const delayMs = tool.autoPasteDelayMs ?? 1800;

          return (
            <div
              key={tool.key}
              className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-slate-200 bg-white/80 px-4 py-3"
            >
              <div className="min-w-[180px] flex-1">
                <div className="flex items-center gap-2">
                  <MonitorSmartphone size={14} className="shrink-0 text-indigo-500" />
                  <span className="text-xs font-medium text-slate-800">{tool.name}</span>
                  <span className="font-mono text-[10px] text-slate-400">{tool.key}</span>
                  {busy ? (
                    <Loader2 size={12} className="animate-spin text-indigo-500" />
                  ) : null}
                </div>
                <p className="mt-0.5 text-[10.5px] text-slate-400">
                  {autoPaste
                    ? autoSubmit
                      ? `唤起后等待 ${(delayMs / 1000).toFixed(1)}s 自动粘贴并回车发送`
                      : `唤起后等待 ${(delayMs / 1000).toFixed(1)}s 自动粘贴（不自动发送）`
                    : "仅复制到剪贴板，需手动切窗口粘贴"}
                </p>
              </div>

              <div className="flex flex-wrap items-center gap-4">
                <Toggle
                  checked={autoPaste}
                  onChange={(value) => void updateTool(tool, { autoPaste: value })}
                  label="自动粘贴"
                />
                <div className={autoPaste ? "" : "pointer-events-none opacity-45"}>
                  <Toggle
                    checked={autoSubmit}
                    onChange={(value) => void updateTool(tool, { autoSubmit: value })}
                    label="自动发送"
                  />
                </div>
                {tool.mcpEnabled ? (
                  <Toggle
                    checked={mcpShortPrompt}
                    onChange={(value) => void updateTool(tool, { mcpShortPrompt: value })}
                    label="MCP 精简口令"
                  />
                ) : null}
                <select
                  value={
                    DELAY_OPTIONS.some((o) => o.value === delayMs)
                      ? delayMs
                      : 1800
                  }
                  disabled={!autoPaste || busy}
                  onChange={(event) =>
                    void updateTool(tool, {
                      autoPasteDelayMs: Number(event.target.value),
                    })
                  }
                  className="rounded-lg border border-slate-200 bg-white px-2 py-1 text-[11px] text-slate-700 outline-none focus:border-indigo-400 disabled:opacity-45"
                  title="唤起应用后等待窗口就绪的延迟"
                >
                  {DELAY_OPTIONS.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.label}
                    </option>
                  ))}
                </select>
              </div>
            </div>
          );
        })}
      </div>
    </SectionCard>
  );
}
