import { useEffect, useState } from "react";
import {
  CheckCheck,
  ClipboardCopy,
  FolderOpen,
  History,
  Package,
  Paperclip,
  Terminal,
  X,
} from "lucide-react";
import { api } from "../../lib/api";
import type { TaskItem, ToastTone } from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import type { DetailTabKey } from "./helpers";
import { ArtifactsTab } from "./detail/ArtifactsTab";
import { AttachmentsTab } from "./detail/AttachmentsTab";
import { HistoryTab } from "./detail/HistoryTab";
import { LogTab } from "./detail/LogTab";

const DETAIL_TABS = [
  { key: "artifacts", label: "产物", icon: Package },
  { key: "attachments", label: "附件", icon: Paperclip },
  { key: "history", label: "执行历史", icon: History },
  { key: "log", label: "运行日志", icon: Terminal },
] as const;

export interface TaskDetailDrawerProps {
  task: TaskItem;
  initialTab: DetailTabKey;
  onClose: () => void;
  onReview: (task: TaskItem) => void;
  onCopyAttachments: (task: TaskItem) => void;
  notify: (message: string, tone?: ToastTone) => void;
}

export function TaskDetailDrawer({
  task,
  initialTab,
  onClose,
  onReview,
  onCopyAttachments,
  notify,
}: TaskDetailDrawerProps) {
  const [tab, setTab] = useState<DetailTabKey>(initialTab);

  useEffect(() => {
    setTab(initialTab);
  }, [initialTab, task.id]);

  return (
    <div className="fixed bottom-0 left-60 right-0 z-40 flex h-[52vh] flex-col border-t border-slate-800 bg-slate-950 shadow-2xl">
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-white/10 px-5">
        <div className="flex min-w-0 items-center gap-3 text-xs text-slate-300">
          <span className="truncate font-medium">{task.title}</span>
          <span className="font-mono text-[10px] text-slate-500">{task.id.slice(0, 8)}</span>
          <div className="flex items-center rounded-lg bg-white/5 p-0.5">
            {DETAIL_TABS.map(({ key, label, icon: Icon }) => (
              <button
                key={key}
                onClick={() => setTab(key)}
                className={cn(
                  "flex items-center gap-1 rounded-md px-2 py-1 text-[11px] transition",
                  tab === key
                    ? "bg-white/10 text-white"
                    : "text-slate-400 hover:text-slate-200",
                )}
              >
                <Icon size={12} /> {label}
              </button>
            ))}
          </div>
        </div>
        <div className="flex items-center gap-2">
          {task.status === "waiting_review" ? (
            <button
              onClick={() => onReview(task)}
              className="flex items-center gap-1 rounded-md bg-violet-500/20 px-2 py-1 text-[11px] text-violet-200 transition hover:bg-violet-500/30"
            >
              <CheckCheck size={13} /> 审核
            </button>
          ) : null}
          {task.attachments.length > 0 ? (
            <button
              onClick={() => onCopyAttachments(task)}
              title="把附件文件复制到剪贴板，可直接粘进 CLI / AI 客户端"
              className="flex items-center gap-1 rounded-md px-2 py-1 text-[11px] text-slate-300 transition hover:bg-white/10 hover:text-white"
            >
              <ClipboardCopy size={13} /> 复制附件
            </button>
          ) : null}
          {task.outputDir ? (
            <button
              onClick={() =>
                api.openOutputDir(task.outputDir!).catch((error) =>
                  notify(errText(error), "error"),
                )
              }
              className="flex items-center gap-1 rounded-md px-2 py-1 text-[11px] text-slate-400 transition hover:bg-white/10 hover:text-slate-200"
            >
              <FolderOpen size={13} /> 产物目录
            </button>
          ) : null}
          <button
            onClick={onClose}
            className="rounded-md p-1 text-slate-400 transition hover:bg-white/10 hover:text-slate-200"
            title="关闭"
          >
            <X size={15} />
          </button>
        </div>
      </div>

      {tab === "artifacts" ? (
        <ArtifactsTab key={`artifacts-${task.id}`} taskId={task.id} notify={notify} />
      ) : null}
      {tab === "attachments" ? (
        <AttachmentsTab
          key={`attachments-${task.id}`}
          taskId={task.id}
          attachments={task.attachments}
        />
      ) : null}
      {tab === "history" ? (
        <HistoryTab key={`history-${task.id}`} taskId={task.id} notify={notify} />
      ) : null}
      {tab === "log" ? (
        <LogTab key={`log-${task.id}`} taskId={task.id} notify={notify} />
      ) : null}
    </div>
  );
}
