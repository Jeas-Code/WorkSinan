import { useCallback, useEffect, useState } from "react";
import { writeText as writeClipboardText } from "@tauri-apps/plugin-clipboard-manager";
import {
  BellRing,
  Copy,
  Globe,
  Loader2,
  Play,
  RefreshCw,
  Save,
  Send,
  ShieldAlert,
  Square,
} from "lucide-react";
import { api } from "../../lib/api";
import { useConfirm } from "../../lib/confirm";
import type {
  Bootstrap,
  ImPushConfig,
  ToastTone,
  TunnelStatus,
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

const PROVIDERS = [
  { key: "feishu", label: "飞书机器人（支持交互卡片审批）" },
  { key: "dingtalk", label: "钉钉机器人（支持 HMAC 验签）" },
  { key: "wecom", label: "企业微信机器人" },
  { key: "custom", label: "自定义 JSON Webhook" },
];

export function ImPushSection({
  bootstrap,
  refreshBootstrap,
  notify,
}: Props) {
  const confirm = useConfirm();
  const [cfg, setCfg] = useState<ImPushConfig>(bootstrap.imPush);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [revoking, setRevoking] = useState(false);
  const [tunnel, setTunnel] = useState<TunnelStatus | null>(null);
  const [tunnelBusy, setTunnelBusy] = useState(false);

  useEffect(() => {
    setCfg(bootstrap.imPush);
  }, [bootstrap.imPush]);

  const loadTunnel = useCallback(async () => {
    try {
      const status = await api.getTunnelStatus();
      setTunnel(status);
    } catch {
      // ignore probe failures
    }
  }, []);

  useEffect(() => {
    void loadTunnel();
  }, [loadTunnel]);

  const handleSave = async () => {
    setSaving(true);
    try {
      const saved = await api.saveImPushConfig(cfg);
      setCfg(saved.imPush);
      await refreshBootstrap();
      notify("外部 IM 双向推送与回调配置已保存", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleTest = async () => {
    setTesting(true);
    try {
      await api.testImPush(cfg);
      notify("测试通知已发送，请在对应 IM 群内查收", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setTesting(false);
    }
  };

  const handleStartTunnel = async () => {
    setTunnelBusy(true);
    try {
      const next = await api.startCloudflareTunnel();
      setTunnel(next);
      if (next.publicUrl) {
        setCfg((prev) => ({ ...prev, publicCallbackUrl: next.publicUrl }));
      }
      await refreshBootstrap();
      notify(`已开启公网回调隧道：${next.publicUrl ?? ""}`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setTunnelBusy(false);
    }
  };

  const handleStopTunnel = async () => {
    setTunnelBusy(true);
    try {
      const next = await api.stopCloudflareTunnel();
      setTunnel(next);
      notify("已停止 Cloudflare 临时隧道", "info");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setTunnelBusy(false);
    }
  };

  const handleRevokeAll = async () => {
    if (
      !(await confirm({
        title: "撤销全部外部回调凭据",
        message:
          "将立即清空 Webhook Token、IM 加签密钥、飞书校验 Token / Encrypt Key 与公网回调地址，并停止运行中的 Cloudflare 临时隧道。确定继续吗？",
      }))
    ) {
      return;
    }
    setRevoking(true);
    try {
      const next = await api.revokeAllExternalCredentials();
      setCfg(next.imPush);
      await refreshBootstrap();
      await loadTunnel();
      notify("已撤销全部外部回调凭据并关闭公网隧道", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setRevoking(false);
    }
  };

  const copyText = (text: string, label: string) => {
    writeClipboardText(text)
      .then(() => notify(`已复制 ${label}`, "success"))
      .catch(() => notify("复制失败，请手动复制", "error"));
  };

  const callbackBase =
    cfg.publicCallbackUrl?.trim().replace(/\/+$/, "") ||
    tunnel?.publicUrl?.replace(/\/+$/, "") ||
    `http://${bootstrap.mcp.host}:${bootstrap.mcp.port}`;

  const callbackEndpoints = [
    { label: "飞书卡片/事件回调", url: `${callbackBase}/webhook/im/feishu` },
    { label: "钉钉机器人回调", url: `${callbackBase}/webhook/im/dingtalk` },
    { label: "企业微信回调", url: `${callbackBase}/webhook/im/wecom` },
    { label: "通用远程回复接口", url: `${callbackBase}/webhook/task/reply` },
  ];

  return (
    <SectionCard
      title="外部 IM 双向触达与内网穿透"
      description="支持飞书交互卡片一键审批、钉钉/企微原生签名回调，以及 Cloudflare Tunnel / Tailscale 外网穿透接入"
      actions={
        <div className="flex items-center gap-2">
          <BellRing size={14} className="text-indigo-500" />
          <Toggle
            checked={cfg.enabled}
            onChange={(enabled) => setCfg((prev) => ({ ...prev, enabled }))}
            label={cfg.enabled ? "已开启" : "已关闭"}
          />
        </div>
      }
    >
      <div className="space-y-4">
        <div className="grid gap-3 md:grid-cols-2">
          <div>
            <label className="mb-1 block text-[11px] font-medium text-slate-600">
              IM 平台类型
            </label>
            <select
              value={cfg.provider}
              onChange={(e) =>
                setCfg((prev) => ({ ...prev, provider: e.target.value }))
              }
              className={inputClass}
            >
              {PROVIDERS.map((p) => (
                <option key={p.key} value={p.key}>
                  {p.label}
                </option>
              ))}
            </select>
          </div>

          <div>
            <label className="mb-1 block text-[11px] font-medium text-slate-600">
              加签密钥 Secret（飞书/钉钉签名校验，可选）
            </label>
            <input
              type="password"
              value={cfg.secret ?? ""}
              onChange={(e) =>
                setCfg((prev) => ({
                  ...prev,
                  secret: e.target.value || null,
                }))
              }
              placeholder="SEC... 或飞书机器人签名密钥"
              className={inputClass}
            />
          </div>
        </div>

        <div>
          <label className="mb-1 block text-[11px] font-medium text-slate-600">
            群机器人 Webhook 地址
          </label>
          <input
            value={cfg.webhookUrl}
            onChange={(e) =>
              setCfg((prev) => ({ ...prev, webhookUrl: e.target.value }))
            }
            placeholder="https://open.feishu.cn/open-apis/bot/v2/hook/..."
            className={inputClass}
          />
        </div>

        {cfg.provider === "feishu" ? (
          <div className="grid gap-3 md:grid-cols-2">
            <div>
              <label className="mb-1 block text-[11px] font-medium text-slate-600">
                飞书 Verification Token（回调握手校验，可选）
              </label>
              <input
                type="password"
                value={cfg.feishuVerificationToken ?? ""}
                onChange={(e) =>
                  setCfg((prev) => ({
                    ...prev,
                    feishuVerificationToken: e.target.value || null,
                  }))
                }
                placeholder="飞书开放平台事件订阅 Verification Token"
                className={inputClass}
              />
            </div>
            <div>
              <label className="mb-1 block text-[11px] font-medium text-slate-600">
                飞书 Encrypt Key（X-Lark-Signature 验签，可选）
              </label>
              <input
                type="password"
                value={cfg.feishuEncryptKey ?? ""}
                onChange={(e) =>
                  setCfg((prev) => ({
                    ...prev,
                    feishuEncryptKey: e.target.value || null,
                  }))
                }
                placeholder="飞书开放平台 Encrypt Key"
                className={inputClass}
              />
            </div>
          </div>
        ) : null}

        {/* 触发事件开关 */}
        <div className="grid gap-2 sm:grid-cols-3">
          <div className="flex items-center justify-between rounded-xl border border-slate-200 px-3 py-2">
            <span className="text-xs text-slate-700">AI 发起澄清提问</span>
            <Toggle
              checked={cfg.notifyOnClarification}
              onChange={(notifyOnClarification) =>
                setCfg((prev) => ({ ...prev, notifyOnClarification }))
              }
            />
          </div>
          <div className="flex items-center justify-between rounded-xl border border-slate-200 px-3 py-2">
            <span className="text-xs text-slate-700">任务完成待审核</span>
            <Toggle
              checked={cfg.notifyOnWaitingReview}
              onChange={(notifyOnWaitingReview) =>
                setCfg((prev) => ({ ...prev, notifyOnWaitingReview }))
              }
            />
          </div>
          <div className="flex items-center justify-between rounded-xl border border-slate-200 px-3 py-2">
            <span className="text-xs text-slate-700">任务执行失败/超限</span>
            <Toggle
              checked={cfg.notifyOnFailed}
              onChange={(notifyOnFailed) =>
                setCfg((prev) => ({ ...prev, notifyOnFailed }))
              }
            />
          </div>
        </div>

        {/* 内网穿透与公网回调 */}
        <div className="rounded-2xl border border-slate-200 bg-slate-50/70 p-3.5 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Globe size={14} className="text-indigo-500" />
              <span className="text-xs font-medium text-slate-800">
                公网回调隧道（内网穿透）
              </span>
              {tunnel?.running ? (
                <span className="rounded-full bg-emerald-100 px-2 py-0.5 text-[10px] font-medium text-emerald-700">
                  隧道运行中
                </span>
              ) : null}
            </div>
            <div className="flex items-center gap-1.5">
              <SecondaryButton onClick={() => void loadTunnel()}>
                <RefreshCw size={12} /> 探测工具
              </SecondaryButton>
              {tunnel?.running ? (
                <SecondaryButton
                  onClick={() => void handleStopTunnel()}
                  disabled={tunnelBusy}
                >
                  {tunnelBusy ? (
                    <Loader2 size={12} className="animate-spin" />
                  ) : (
                    <Square size={12} />
                  )}
                  停止隧道
                </SecondaryButton>
              ) : (
                <SecondaryButton
                  onClick={() => void handleStartTunnel()}
                  disabled={tunnelBusy || !tunnel?.cloudflaredAvailable}
                  title={
                    tunnel?.cloudflaredAvailable
                      ? "通过 cloudflared 一键暴露本地回调端口；公网 MCP 请求需要 Webhook Token"
                      : "请先安装 cloudflared（brew install cloudflared）"
                  }
                >
                  {tunnelBusy ? (
                    <Loader2 size={12} className="animate-spin" />
                  ) : (
                    <Play size={12} />
                  )}
                  一键开启 Cloudflare 隧道
                </SecondaryButton>
              )}
            </div>
          </div>

          {tunnel ? (
            <p className="text-[11px] text-slate-500">{tunnel.message}</p>
          ) : null}
          <p className="text-[11px] leading-5 text-amber-700">
            公网隧道会转发本地回调端口。配置公网回调地址后，MCP 请求也必须携带 Webhook Token。
          </p>

          <div>
            <label className="mb-1 block text-[11px] font-medium text-slate-600">
              公网回调根地址（填写后飞书推送将自动附带「通过审核 / 打回重做」交互按钮）
            </label>
            <input
              value={cfg.publicCallbackUrl ?? ""}
              onChange={(e) =>
                setCfg((prev) => ({
                  ...prev,
                  publicCallbackUrl: e.target.value || null,
                }))
              }
              placeholder="https://xxxx.trycloudflare.com 或 https://your-host.ts.net"
              className={inputClass}
            />
          </div>

          <div className="grid gap-1.5 sm:grid-cols-2">
            {callbackEndpoints.map((ep) => (
              <div
                key={ep.label}
                className="flex items-center justify-between gap-2 rounded-xl border border-slate-200 bg-white px-2.5 py-1.5"
              >
                <div className="min-w-0">
                  <p className="text-[10.5px] font-medium text-slate-600">
                    {ep.label}
                  </p>
                  <p className="truncate font-mono text-[10px] text-slate-400">
                    {ep.url}
                  </p>
                </div>
                <button
                  type="button"
                  onClick={() => copyText(ep.url, ep.label)}
                  className="shrink-0 rounded-md p-1 text-slate-400 hover:bg-slate-100 hover:text-indigo-600"
                  title="复制回调地址"
                >
                  <Copy size={12} />
                </button>
              </div>
            ))}
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2">
          <SecondaryButton
            onClick={() => void handleRevokeAll()}
            disabled={revoking}
            title="一键清空 Webhook Token、IM 密钥与公网隧道"
          >
            {revoking ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <ShieldAlert size={13} className="text-rose-500" />
            )}
            撤销全部外部凭据
          </SecondaryButton>
          <div className="flex flex-wrap items-center gap-2">
            <SecondaryButton onClick={() => void handleTest()} disabled={testing}>
              {testing ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <Send size={13} />
              )}
              发送测试通知
            </SecondaryButton>
            <PrimaryButton onClick={() => void handleSave()} disabled={saving}>
              {saving ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <Save size={13} />
              )}
              保存配置
            </PrimaryButton>
          </div>
        </div>
      </div>
    </SectionCard>
  );
}
