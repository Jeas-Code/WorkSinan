import { useState } from "react";
import { CheckCheck, Loader2, SquareCheck, XCircle } from "lucide-react";
import type { TaskItem } from "../../lib/types";
import {
  Field,
  Modal,
  PrimaryButton,
  SecondaryButton,
  textareaClass,
} from "../../components/ui";

export function ReviewModal({
  task,
  busy,
  onClose,
  onSubmit,
}: {
  task: TaskItem;
  busy: boolean;
  onClose: () => void;
  onSubmit: (approved: boolean, note: string, archiveToKnowledge: boolean) => void;
}) {
  const [note, setNote] = useState("");
  const [archiveToKnowledge, setArchiveToKnowledge] = useState(false);
  return (
    <Modal
      open
      onClose={onClose}
      title="审核任务产物"
      description={`「${task.title}」执行完成后等待人工确认，通过后任务结束，打回则回到待办。`}
      width="max-w-lg"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          <SecondaryButton onClick={() => onSubmit(false, note, false)} disabled={busy}>
            <XCircle size={13} /> 打回待办
          </SecondaryButton>
          <PrimaryButton
            onClick={() => onSubmit(true, note, archiveToKnowledge)}
            disabled={busy}
          >
            {busy ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <CheckCheck size={13} />
            )}
            {archiveToKnowledge ? "通过并沉淀知识库" : "通过并完成"}
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-3">
        <Field label="审核备注" hint="可选，打回时建议说明原因">
          <textarea
            value={note}
            onChange={(event) => setNote(event.target.value)}
            rows={4}
            placeholder="例如：数据口径需要再确认 / 产物缺少对比表…"
            className={textareaClass}
          />
        </Field>
        <label className="flex cursor-pointer items-center gap-2 rounded-lg border border-slate-200 bg-slate-50/80 px-3 py-2 text-xs text-slate-700 hover:bg-slate-100/70">
          <input
            type="checkbox"
            checked={archiveToKnowledge}
            onChange={(event) => setArchiveToKnowledge(event.target.checked)}
            className="rounded border-slate-300 text-indigo-600"
          />
          <span>通过时顺手将交付结论（RESULT.md）沉淀至知识库，供后续任务自动召回</span>
        </label>
      </div>
    </Modal>
  );
}

/** 桌面工具的产物由用户在外部 AI 应用里生成，需要手动告知 WorkSinan 何时完成 */
export function DesktopCompleteModal({
  task,
  busy,
  onClose,
  onSubmit,
}: {
  task: TaskItem;
  busy: boolean;
  onClose: () => void;
  onSubmit: (summary: string) => void;
}) {
  const [summary, setSummary] = useState("");
  return (
    <Modal
      open
      onClose={onClose}
      title="标记桌面任务完成"
      description={`「${task.title}」由桌面 AI 工具外部执行。确认产物已写入工作区后，这里会生成 RESULT.md 并转入待审核。`}
      width="max-w-lg"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          <PrimaryButton onClick={() => onSubmit(summary)} disabled={busy}>
            {busy ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <SquareCheck size={13} />
            )}
            确认完成
          </PrimaryButton>
        </>
      }
    >
      <Field label="完成摘要" hint="可选；留空则以产物目录中的文件为准">
        <textarea
          value={summary}
          onChange={(event) => setSummary(event.target.value)}
          rows={4}
          placeholder="例如：已在 WorkBuddy 中生成需求评审结论与任务拆分表"
          className={textareaClass}
        />
      </Field>
    </Modal>
  );
}
