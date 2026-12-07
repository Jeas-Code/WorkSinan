import { useEffect, useState } from "react";
import { BellRing, Loader2, Save, Send } from "lucide-react";
import { api } from "../../lib/api";
import type { Bootstrap, ImPushConfig, ToastTone } from "../../lib/types";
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
  { value: "feishu", label: "飞书机器人" },
  { value: "wecom", label: "企业微信机器人" },
  { value: "dingtalk", label: "钉钉机器人" },
  { value: "custom", label: "自定义 Webhook" },
] as const;

export function ImPushSection({ bootstrap, refreshBootstrap, notify }: Props) {
  const [form, setForm] = useState<ImPushConfig>(() => ({
    ...bootstrap.imPush,
  }));
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);

  useEffect(() => {
    setForm({ ...bootstrap.imPush });
  }, [bootstrap.imPush]);

  const saveConfig = async () => {
    setSaving(true);
    try {
      await api.saveImPushConfig(form);
      await refreshBootstrap();
      notify("外部 IM 推送配置已保存", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSaving(false);
    }
  };

  const sendTest = async () => {
    if (!form.webhookUrl.trim()) {
      notify("请先填写机器人 Webhook 地址", "error");
      return;
    }
    setTesting(true);
    try {
      await api.testImPush(form);
      notify("测试消息已发送，请查看目标群聊", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setTesting(false);
    }
  };

  const replyEndpoint = `http://${bootstrap.mcp.host}:${bootstrap.mcp.port}/webhook/task/reply`;

  return (
    <SectionCard
      title="外部 IM 双向触达（飞书 / 企微 / 钉钉）"
      description="AI 发起澄清提问或任务进入待审核时，自动推送提醒到手机端群机器人；配合下方远程回复接口可直接审批或回复澄清"
      actions={
        <Toggle
          checked={form.enabled}
          onChange={(enabled) => setForm((prev) => ({ ...prev, enabled }))}
          label={form.enabled ? "已开启" : "已关闭"}
        />
      }
    >
      <div className="space-y-3">
        <div className="grid gap-3 md:grid-cols-3">
          <div>
            <label className="mb-1 block text-[11px] font-medium text-slate-600">
              机器人平台
            </label>
            <select
              value={form.provider}
              onChange={(e) =>
                setForm((prev) => ({ ...prev, provider: e.target.value }))
              }
              className={inputClass}
            >
              {PROVIDERS.map((p) => (
                <option key={p.value} value={p.value}>
                  {p.label}
                </option>
              ))}
            </select>
          </div>
          <div className="md:col-span-2">
            <label className="mb-1 block text-[11px] font-medium text-slate-600">
              机器人 Webhook 地址
            </label>
            <input
              type="url"
              value={form.webhookUrl}
              onChange={(e) =>
                setForm((prev) => ({ ...prev, webhookUrl: e.target.value }))
              }
              placeholder="https://open.feishu.cn/open-apis/bot/v2/hook/..."
              className={inputClass}
            />
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-5 rounded-2xl border border-slate-200 bg-slate-50/60 px-4 py-3">
          <div className="flex items-center gap-2">
            <BellRing size={13} className="text-indigo-500" />
            <span className="text-xs font-medium text-slate-700">推送触发时机：</span>
          </div>
          <Toggle
            checked={form.notifyOnClarification}
            onChange={(v) =>
              setForm((prev) => ({ ...prev, notifyOnClarification: v }))
            }
            label="AI 请求澄清"
          />
          <Toggle
            checked={form.notifyOnWaitingReview}
            onChange={(v) =>
              setForm((prev) => ({ ...prev, notifyOnWaitingReview: v }))
            }
            label="任务待审核 / 已完成"
          />
          <Toggle
            checked={form.notifyOnFailed}
            onChange={(v) => setForm((prev) => ({ ...prev, notifyOnFailed: v }))}
            label="执行失败"
          />
        </div>

        <div className="rounded-xl border border-slate-200 bg-slate-50 px-3.5 py-2.5 text-[11px] text-slate-600">
          <p className="font-medium text-slate-700">远程回复 / 审批回调接口</p>
          <p className="mt-1 font-mono text-[10.5px] text-slate-500">
            POST {replyEndpoint} · JSON: {"{"} "taskId": "...", "action": "clarify | approve | reject", "message": "..." {"}"}
          </p>
          <p className="mt-0.5 text-[10.5px] text-slate-400">
            提示：若机器人开启了「自定义关键词」安全策略，请添加关键词 <code className="text-slate-600">WorkSinan</code>；远程回调需携带下方 MCP Webhook Token。
          </p>
        </div>

        <div className="flex items-center justify-end gap-2">
          <SecondaryButton onClick={() => void sendTest()} disabled={testing}>
            {testing ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <Send size={13} />
            )}
            发送测试消息
          </SecondaryButton>
          <PrimaryButton onClick={() => void saveConfig()} disabled={saving}>
            {saving ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <Save size={13} />
            )}
            保存 IM 推送
          </PrimaryButton>
        </div>
      </div>
    </SectionCard>
  );
}
