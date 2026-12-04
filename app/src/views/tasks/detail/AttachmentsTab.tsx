import { useState } from "react";
import { ImagePlus, Paperclip } from "lucide-react";
import { api } from "../../../lib/api";
import type { Attachment } from "../../../lib/types";
import { cn, errText } from "../../../lib/utils";
import { formatSize } from "../helpers";

interface AttachmentsTabProps {
  taskId: string;
  attachments: Attachment[];
}

export function AttachmentsTab({ taskId, attachments }: AttachmentsTabProps) {
  const [preview, setPreview] = useState<{
    id: string;
    text: string;
    error?: string;
  } | null>(null);

  const openAttachmentPreview = async (attachment: Attachment) => {
    if (preview?.id === attachment.id) {
      setPreview(null);
      return;
    }
    setPreview({ id: attachment.id, text: "" });
    try {
      const text = await api.readTaskAttachment(taskId, attachment.id);
      setPreview({ id: attachment.id, text });
    } catch (error) {
      setPreview({ id: attachment.id, text: "", error: errText(error) });
    }
  };

  const previewAttachment = attachments.find((item) => item.id === preview?.id);

  return (
    <div className="flex min-h-0 flex-1">
      <aside className="flex w-64 shrink-0 flex-col border-r border-white/10">
        <div className="flex items-center justify-between border-b border-white/10 px-4 py-1.5">
          <span className="text-[10.5px] uppercase tracking-wide text-slate-500">
            任务附件
          </span>
          <span className="text-[10px] text-slate-600">{attachments.length} 个</span>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto py-2">
          {attachments.length === 0 ? (
            <p className="px-4 py-6 text-center text-[11px] leading-5 text-slate-500">
              还没有附件。编辑任务后可在描述下方拖拽或粘贴图片、文件。
            </p>
          ) : (
            attachments.map((item) => (
              <button
                key={item.id}
                onClick={() => void openAttachmentPreview(item)}
                className={cn(
                  "flex w-full items-center gap-2 px-4 py-2 text-left transition",
                  preview?.id === item.id
                    ? "bg-white/10 text-slate-100"
                    : "text-slate-400 hover:bg-white/5 hover:text-slate-200",
                )}
              >
                {item.kind === "image" ? (
                  <ImagePlus size={13} className="shrink-0" />
                ) : (
                  <Paperclip size={13} className="shrink-0" />
                )}
                <span className="min-w-0 flex-1 truncate text-[11.5px]">
                  {item.name}
                </span>
                <span className="shrink-0 text-[10px] text-slate-600">
                  {formatSize(item.size)}
                </span>
              </button>
            ))
          )}
        </div>
        <p className="border-t border-white/10 px-4 py-2 text-[10px] leading-4 text-slate-500">
          执行任务时附件会随上下文交给 AI；点顶部「复制附件」可粘贴进 CLI / AI 客户端。
        </p>
      </aside>
      <section className="min-w-0 flex-1 overflow-y-auto bg-slate-900/60 px-6 py-4">
        {!previewAttachment ? (
          <p className="text-xs text-slate-500">选择左侧附件进行预览</p>
        ) : preview?.error ? (
          <p className="text-xs text-amber-400">{preview.error}</p>
        ) : !preview?.text ? (
          <p className="text-xs text-slate-500">正在加载附件…</p>
        ) : previewAttachment.kind === "image" ? (
          <img
            src={preview.text}
            alt={previewAttachment.name}
            className="max-h-[calc(52vh-120px)] max-w-full rounded-lg border border-white/10 bg-white/5"
          />
        ) : (
          <pre className="whitespace-pre-wrap break-words font-mono text-[11.5px] leading-5 text-slate-300">
            {preview.text}
          </pre>
        )}
      </section>
    </div>
  );
}
