import { useEffect, useState } from "react";
import { Keyboard, Loader2, Save, Sparkles } from "lucide-react";
import { api } from "../../lib/api";
import type { Bootstrap, QuickCaptureConfig, ToastTone } from "../../lib/types";
import { errText } from "../../lib/utils";
import {
  inputClass,
  PrimaryButton,
  SecondaryButton,
  SectionCard,
  Toggle,
} from "../../components/ui";

interface Props {
  bootstrap: Bootstrap;
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}

const PRESET_SHORTCUTS = [
  { value: "CommandOrControl+Shift+Space", label: "⌘/Ctrl + Shift + Space" },
  { value: "Alt+Space", label: "Option/Alt + Space" },
  { value: "CommandOrControl+Shift+K", label: "⌘/Ctrl + Shift + K" },
  { value: "CommandOrControl+Alt+Space", label: "⌘/Ctrl + Option/Alt + Space" },
];

export function QuickCaptureSection({
  bootstrap,
  refreshBootstrap,
  notify,
}: Props) {
  const [cfg, setCfg] = useState<QuickCaptureConfig>(bootstrap.quickCapture);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    setCfg(bootstrap.quickCapture);
  }, [bootstrap.quickCapture]);

  const handleSave = async () => {
    setSaving(true);
    try {
      const saved = await api.saveQuickCaptureConfig(cfg);
      setCfg(saved);
      await refreshBootstrap();
      notify(
        saved.enabled
          ? `全局悬浮快记快捷键已生效：${saved.shortcut}`
          : "已关闭全局悬浮快记快捷键",
        "success",
      );
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSaving(false);
    }
  };

  const handlePreview = async () => {
    try {
      await api.toggleQuickCapture();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  return (
    <SectionCard
      title="全局快捷键悬浮快记框"
      description="在任意软件里按下全局快捷键即可呼出轻量悬浮窗，支持粘贴截图/附件并直接选择 AI CLI、AI 应用或 @数字员工 提问与记待办"
      actions={
        <SecondaryButton onClick={() => void handlePreview()}>
          <Sparkles size={13} /> 立即呼出试用
        </SecondaryButton>
      }
    >
      <div className="space-y-3">
        <div className="flex items-center justify-between gap-4 rounded-2xl border border-slate-200 px-4 py-3">
          <div>
            <p className="text-xs font-medium text-slate-700">
              启用全局快捷键唤起悬浮窗
            </p>
            <p className="mt-0.5 text-[10.5px] text-slate-400">
              开启后在系统任意窗口按下下方快捷键即可随时记录或派活，也可从系统托盘菜单打开。
            </p>
          </div>
          <Toggle
            checked={cfg.enabled}
            onChange={(enabled) => setCfg((prev) => ({ ...prev, enabled }))}
            label={cfg.enabled ? "已开启" : "已关闭"}
          />
        </div>

        <div className="grid gap-3 md:grid-cols-2">
          <div>
            <label className="mb-1 flex items-center gap-1.5 text-[11px] font-medium text-slate-600">
              <Keyboard size={12} /> 全局快捷键组合
            </label>
            <input
              value={cfg.shortcut}
              onChange={(e) =>
                setCfg((prev) => ({ ...prev, shortcut: e.target.value }))
              }
              placeholder="CommandOrControl+Shift+Space"
              className={inputClass}
            />
            <div className="mt-1.5 flex flex-wrap gap-1">
              {PRESET_SHORTCUTS.map((preset) => (
                <button
                  key={preset.value}
                  type="button"
                  onClick={() =>
                    setCfg((prev) => ({ ...prev, shortcut: preset.value }))
                  }
                  className="rounded-md border border-slate-200 bg-slate-50 px-2 py-0.5 text-[10px] text-slate-600 transition hover:border-indigo-300 hover:text-indigo-700"
                >
                  {preset.label}
                </button>
              ))}
            </div>
          </div>

          <div>
            <label className="mb-1 block text-[11px] font-medium text-slate-600">
              悬浮窗默认直连 AI 工具
            </label>
            <select
              value={cfg.defaultTool ?? ""}
              onChange={(e) =>
                setCfg((prev) => ({
                  ...prev,
                  defaultTool: e.target.value || null,
                }))
              }
              className={inputClass}
            >
              <option value="">自动使用第一个已配置工具</option>
              {bootstrap.tools.map((tool) => (
                <option key={tool.key} value={tool.key}>
                  {tool.name} ({tool.mode})
                </option>
              ))}
            </select>
            <p className="mt-1.5 text-[10.5px] text-slate-400">
              呼出悬浮窗后也可一键切换任意 CLI、桌面 AI 应用或云端大模型。
            </p>
          </div>
        </div>

        <div className="flex items-center justify-between gap-4 rounded-2xl border border-slate-200 bg-slate-50/60 px-4 py-2.5">
          <div>
            <p className="text-xs text-slate-700">窗口失去焦点时自动隐藏</p>
            <p className="mt-0.5 text-[10.5px] text-slate-400">
              默认关闭，避免点击系统文件选择器添加附件时意外隐藏；按 Esc 键可随时隐藏。
            </p>
          </div>
          <Toggle
            checked={cfg.hideOnBlur}
            onChange={(hideOnBlur) =>
              setCfg((prev) => ({ ...prev, hideOnBlur }))
            }
            label={cfg.hideOnBlur ? "开启" : "关闭"}
          />
        </div>

        <div className="flex justify-end">
          <PrimaryButton onClick={() => void handleSave()} disabled={saving}>
            {saving ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <Save size={13} />
            )}
            保存快捷键设置
          </PrimaryButton>
        </div>
      </div>
    </SectionCard>
  );
}
