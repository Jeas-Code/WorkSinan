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
  onSubmit: (approved: boolean, note: string) => void;
}) {
  const [note, setNote] = useState("");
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
          <SecondaryButton onClick={() => onSubmit(false, note)} disabled={busy}>
            <XCircle size={13} /> 打回待办
          </SecondaryButton>
          <PrimaryButton onClick={() => onSubmit(true, note)} disabled={busy}>
            {busy ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <CheckCheck size={13} />
            )}
            通过并完成
          </PrimaryButton>
        </>
      }
    >
      <Field label="审核备注" hint="可选，打回时建议说明原因">
        <textarea
          value={note}
          onChange={(event) => setNote(event.target.value)}
          rows={4}
          placeholder="例如：数据口径需要再确认 / 产物缺少对比表…"
          className={textareaClass}
        />
      </Field>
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
