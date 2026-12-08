import { useEffect, useState } from "react";
import {
  CheckCircle2,
  DownloadCloud,
  Loader2,
  RefreshCw,
  Save,
  ShieldCheck,
} from "lucide-react";
import { api } from "../../lib/api";
import { useTauriEvent } from "../../lib/useTauriEvent";
import type {
  AppUpdateCheck,
  Bootstrap,
  ToastTone,
  UpdaterConfig,
} from "../../lib/types";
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

interface UpdateProgressEvent {
  stage: "downloading" | "installing" | string;
  downloaded?: number;
  total?: number | null;
}

export function UpdateSection({
  bootstrap,
  refreshBootstrap,
  notify,
}: Props) {
  const [cfg, setCfg] = useState<UpdaterConfig>(bootstrap.updater);
  const [saving, setSaving] = useState(false);
  const [checking, setChecking] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [checkResult, setCheckResult] = useState<AppUpdateCheck | null>(null);
  const [progress, setProgress] = useState<UpdateProgressEvent | null>(null);

  useEffect(() => {
    setCfg(bootstrap.updater);
  }, [bootstrap.updater]);

  useTauriEvent<UpdateProgressEvent>("app-update-progress", (payload) => {
    setProgress(payload);
  });

  const handleSave = async () => {
    setSaving(true);
    try {
      const saved = await api.saveUpdaterConfig(cfg);
      setCfg(saved);
      await refreshBootstrap();
      notify("自动更新配置已保存", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleCheck = async () => {
    setChecking(true);
    setProgress(null);
    try {
      const res = await api.checkAppUpdate();
      setCheckResult(res);
      notify(res.message, res.available ? "success" : "info");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setChecking(false);
    }
  };

  const handleInstall = async () => {
    setInstalling(true);
    setProgress({ stage: "downloading", downloaded: 0, total: null });
    try {
      await api.installAppUpdate();
    } catch (error) {
      notify(errText(error), "error");
      setInstalling(false);
    }
  };

  const percent =
    progress?.stage === "downloading" &&
    progress.total &&
    progress.total > 0 &&
    progress.downloaded
      ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100))
      : null;

  return (
    <SectionCard
      title="应用自动更新（tauri-plugin-updater）"
      description="配置发版清单地址与签名公钥后，支持一键验签下载并重启升级，无需手动替换安装包"
      actions={
        <span className="rounded-lg bg-slate-100 px-2.5 py-1 font-mono text-[11px] text-slate-600">
          当前版本 v{bootstrap.appVersion}
        </span>
      }
    >
      <div className="space-y-3">
        <div className="grid gap-3 md:grid-cols-2">
          <div>
            <label className="mb-1 block text-[11px] font-medium text-slate-600">
              更新源清单 URL
            </label>
            <input
              value={cfg.endpoint ?? ""}
              onChange={(e) =>
                setCfg((prev) => ({
                  ...prev,
                  endpoint: e.target.value || null,
                }))
              }
              placeholder="输入更新清单 JSON 地址"
              className={inputClass}
            />
          </div>
          <div>
            <label className="mb-1 flex items-center gap-1 text-[11px] font-medium text-slate-600">
              <ShieldCheck size={12} /> 签名公钥
            </label>
            <input
              value={cfg.pubkey ?? ""}
              onChange={(e) =>
                setCfg((prev) => ({
                  ...prev,
                  pubkey: e.target.value || null,
                }))
              }
              placeholder="粘贴发布签名公钥"
              className={inputClass}
            />
          </div>
        </div>

        <div className="flex items-center justify-between gap-4 rounded-2xl border border-slate-200 bg-slate-50/60 px-4 py-2.5">
          <div>
            <p className="text-xs text-slate-700">启动时自动检查新版本</p>
            <p className="mt-0.5 text-[10.5px] text-slate-400">
              未配置更新源与签名公钥时不会发起外部网络请求；准备发版时配置即可启用。
            </p>
          </div>
          <Toggle
            checked={cfg.autoCheck}
            onChange={(autoCheck) =>
              setCfg((prev) => ({ ...prev, autoCheck }))
            }
            label={cfg.autoCheck ? "开启" : "关闭"}
          />
        </div>

        {checkResult ? (
          <div
            className={
              checkResult.available
                ? "rounded-2xl border border-emerald-200 bg-emerald-50/70 p-3.5 text-xs text-emerald-900"
                : "rounded-2xl border border-slate-200 bg-slate-50/80 p-3.5 text-xs text-slate-700"
            }
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 font-medium">
                <CheckCircle2
                  size={14}
                  className={
                    checkResult.available ? "text-emerald-600" : "text-slate-400"
                  }
                />
                <span>{checkResult.message}</span>
              </div>
              {checkResult.available ? (
                <PrimaryButton
                  onClick={() => void handleInstall()}
                  disabled={installing}
                >
                  {installing ? (
                    <Loader2 size={13} className="animate-spin" />
                  ) : (
                    <DownloadCloud size={13} />
                  )}
                  立即下载并重启安装
                </PrimaryButton>
              ) : null}
            </div>
            {checkResult.notes ? (
              <pre className="mt-2 whitespace-pre-wrap rounded-xl bg-white/80 p-2.5 font-sans text-[11px] leading-relaxed text-slate-600">
                {checkResult.notes}
              </pre>
            ) : null}
            {progress ? (
              <div className="mt-2.5">
                <div className="flex items-center justify-between text-[11px] text-emerald-800">
                  <span>
                    {progress.stage === "installing"
                      ? "正在校验签名并安装更新，完成后将自动重启…"
                      : "正在下载更新包…"}
                  </span>
                  {percent != null ? <span>{percent}%</span> : null}
                </div>
                <div className="mt-1 h-1.5 w-full overflow-hidden rounded-full bg-emerald-200/70">
                  <div
                    className="h-full rounded-full bg-emerald-600 transition-all"
                    style={{ width: `${percent ?? 35}%` }}
                  />
                </div>
              </div>
            ) : null}
          </div>
        ) : null}

        <div className="flex flex-wrap items-center justify-end gap-2">
          <SecondaryButton onClick={() => void handleCheck()} disabled={checking}>
            {checking ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <RefreshCw size={13} />
            )}
            检查更新
          </SecondaryButton>
          <PrimaryButton onClick={() => void handleSave()} disabled={saving}>
            {saving ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <Save size={13} />
            )}
            保存更新配置
          </PrimaryButton>
        </div>
      </div>
    </SectionCard>
  );
}
