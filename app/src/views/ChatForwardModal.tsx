import { useEffect, useRef, useState } from "react";
import { Field, Modal, PrimaryButton, SecondaryButton, inputClass } from "../components/ui";
import { api } from "../lib/api";
import { chatForward, type ForwardPreview } from "../lib/chatForward";
import type { ChatGroup, ChatMessage, ChatTopic, ToastTone } from "../lib/types";
import { errText } from "../lib/utils";
import { forwardTargets, mayConfirmForward } from "./chatTopicScope";

const permissions: Record<string, string> = { readonly: "只读", workspace: "工作区", full_local: "完整本机访问" };
const modes: Record<string, string> = { conservative: "保守", smart: "智能", autonomous: "自主" };

interface Props {
  message: ChatMessage;
  source: ChatTopic;
  groups: ChatGroup[];
  onClose: () => void;
  notify: (message: string, tone?: ToastTone) => void;
}

export function ChatForwardModal({ message, source, groups, onClose, notify }: Props) {
  const [group, setGroup] = useState("");
  const [topic, setTopic] = useState("");
  const [options, setOptions] = useState<ChatTopic[]>([]);
  const [preview, setPreview] = useState<ForwardPreview | null>(null);
  const [accepted, setAccepted] = useState(false);
  const [sending, setSending] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  const submitting = useRef(false);

  useEffect(() => {
    if (!group) return;
    let current = true;
    setError("");
    setLoading(true);
    const request = topic ? chatForward.preview(message.id, group, topic).then(p => {
      if (current) setPreview(p);
    }) : api.listChatTopics(group).then(all => {
      if (current) setOptions(forwardTargets(all, group, source.projectId));
    });
    request.catch(e => {
      if (current) setError(errText(e));
    }).finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [group, topic, message.id, source.projectId, retry]);

  const ready = mayConfirmForward(accepted, preview?.receipt, loading || sending);
  async function send() {
    if (!ready || !preview || submitting.current) return;
    submitting.current = true;
    setSending(true);
    try {
      await chatForward.confirm(preview.receipt);
      notify("已转发至「" + preview.targetProject + " / " + preview.targetTopic + "」", "success");
      onClose();
    } catch (e) {
      setAccepted(false);
      setPreview(null);
      setError(errText(e));
    } finally {
      submitting.current = false;
      setSending(false);
    }
  }

  return (
    <Modal open title="跨项目转发" width="max-w-2xl" onClose={() => { if (!submitting.current) onClose(); }}
      description={"来源 · " + source.projectName + " / " + source.name}
      footer={<>
        <SecondaryButton disabled={sending} onClick={onClose}>取消</SecondaryButton>
        <PrimaryButton disabled={!ready} onClick={() => void send()}>{sending ? "正在转发…" : "确认转发"}</PrimaryButton>
      </>}>
      <div className="space-y-4 text-sm">
        <div className="grid grid-cols-2 gap-3">
          <Field label="接收群">
            <select aria-label="接收群" className={inputClass} value={group} disabled={sending}
              onChange={e => {
                setGroup(e.target.value); setTopic(""); setOptions([]);
                setPreview(null); setAccepted(false); setError(""); setLoading(false);
              }}>
              <option value="">请选择接收群</option>
              {groups.map(g => <option key={g.id} value={g.id}>{g.name}</option>)}
            </select>
          </Field>
          <Field label="目标项目与话题">
            <select aria-label="目标项目与话题" className={inputClass} value={topic} disabled={!group || !options.length || sending}
              onChange={e => { setTopic(e.target.value); setPreview(null); setAccepted(false); setError(""); }}>
              <option value="">请选择其他项目的话题</option>
              {options.map(t => <option key={t.id} value={t.id}>{t.projectName} / {t.name}</option>)}
            </select>
          </Field>
        </div>
        {loading && <p role="status">正在核对目标与权限…</p>}
        {error ? <p role="alert" className="text-rose-700">{error}
          <button type="button" className="ml-2 underline" onClick={() => setRetry(n => n + 1)}>重新核对</button>
        </p> : group && !loading && !options.length && <p>该群暂无其他项目的可用话题。</p>}
        {preview && <>
          <div className="rounded-lg border border-amber-200 bg-amber-50 p-3 text-xs leading-5 text-amber-950">
            <p className="font-medium">{preview.targetProject} / {preview.targetGroup} / {preview.targetTopic} · {modes[preview.mode] ?? preview.mode}模式</p>
            <p>接收群{preview.allEmployees ? "面向全部启用员工" : "使用指定成员"}。文字会保留在目标话题，后续加入的成员也可能在对话中看到。</p>
            <ul className="mt-1 max-h-32 overflow-y-auto">
              {preview.recipients.map(r => <li key={r.handle} className="break-words">
                {r.name}（＠{r.handle}） · {permissions[r.permission] ?? r.permission} · {r.engine === "cloud_llm" ? "云端" : "本地工具"} · 工具白名单 {r.tools.join("、") || "未指定"}
              </li>)}
              {!preview.recipients.length && <li>当前无已启用员工</li>}
            </ul>
          </div>
          <div>
            <p className="font-medium">实际发送的文字</p>
            <p className="my-1 text-xs text-slate-500">已排除 {preview.removedLines} 行疑似含路径、附件名或链接的内容。仅发送文字，不携带附件或关联任务，不唤醒员工。</p>
            <pre className="max-h-56 overflow-y-auto whitespace-pre-wrap break-words rounded-lg border border-slate-200 p-3 font-sans text-sm">{preview.text}</pre>
          </div>
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-1" checked={accepted} disabled={sending} onChange={e => setAccepted(e.target.checked)} />
            我已核对文字和目标权限，同意将上述内容共享到该话题。
          </label>
        </>}
      </div>
    </Modal>
  );
}
