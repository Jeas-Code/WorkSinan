import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import type { TaskItem, ToastTone } from "../../lib/types";
import { errText } from "../../lib/utils";
import { recoveryDescription, recoveryInput, type Recovery } from "./recovery";

interface Props {
  task: TaskItem;
  notify: (message: string, tone?: ToastTone) => void;
  onResolved: () => void;
}

export function TaskRecoveryPanel({ task, notify, onResolved }: Props) {
  const [plan, setPlan] = useState<Recovery>();
  const [confirmed, setConfirmed] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const processing = useRef(false);
  const live = useRef(true);
  const revision = task.revision ?? 0;
  useEffect(() => {
    live.current = true;
    setConfirmed(false);
    setPlan(undefined);
    setError("");
    let active = true;
    void invoke<Recovery>("task_recovery", { id: task.id }).then(result => {
      if (!active) return;
      if (result.revision === revision) setPlan(result);
      else setError("任务已变化，请重新打开详情。");
    }).catch(e => { if (active) setError(errText(e)); });
    return () => { active = false; live.current = false; };
  }, [task.id, revision, refresh]);

  const resolve = async (manual: boolean) => {
    if (!plan || processing.current) return;
    const input = recoveryInput(task.id, revision, plan, manual, confirmed);
    if (!input) return;
    processing.current = true;
    setBusy(true);
    try {
      await invoke("resolve_task_recovery", { input });
      notify(manual ? "已退回待办，自动执行已关闭。请按需重新派发。" : "产物已提交人工审核，未重新调用 AI。", "success");
      if (live.current) onResolved();
    } catch (e) {
      notify(errText(e), "error");
      if (live.current) setRefresh(value => value + 1);
    } finally {
      processing.current = false;
      if (live.current) setBusy(false);
    }
  };

  return <section className="shrink-0 space-y-1.5 border-b border-white/10 bg-slate-900 px-5 py-3 text-xs text-slate-200">
    <div className="flex flex-wrap items-center gap-3">
      <strong className="text-amber-200">{plan ? recoveryDescription(plan) : error || "正在核对最近一轮执行…"}</strong>
      {plan && <span>找到 {plan.files} 个非空文件</span>}
      <button type="button" disabled={busy} className="ml-auto underline" onClick={() => setRefresh(value => value + 1)}>重新检查</button>
    </div>
    {plan && <>
      <p>{plan.disabled || (plan.verify
        ? "只运行本次验收命令并送审。请先检查上次验收是否已产生外部影响。"
        : "仅将已核对的交付文件送审，不重跑模型或验收命令。")}</p>
      {plan.verify && <code className="block max-h-12 overflow-auto whitespace-pre-wrap break-all rounded bg-black/30 px-2 py-1 text-amber-100">
        {task.verifyCmd}
      </code>}
      <div className="flex flex-wrap items-center gap-3">
        <label className="mr-auto flex items-center gap-2">
          <input type="checkbox" checked={confirmed} disabled={busy} onChange={e => setConfirmed(e.target.checked)} />
          我已核对产物、日志和外部回执，确认可执行所选操作
        </label>
        <button type="button" className="rounded-md border border-white/30 px-2 py-1.5 disabled:opacity-50"
          disabled={!confirmed || busy} onClick={() => void resolve(true)}>退回待办并关闭自动执行</button>
        {!plan.disabled && <button type="button" disabled={!confirmed || busy} onClick={() => void resolve(false)}
          className="rounded-md bg-indigo-600 px-3 py-1.5 text-white disabled:opacity-50">
          {busy ? "处理中…" : plan.verify ? "仅执行验收并送审" : "使用已有产物送审"}
        </button>}
      </div>
    </>}
  </section>;
}
