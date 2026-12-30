import ConditionalDelivery from "./ConditionalDelivery";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  BookPlus,
  CheckCheck,
  ClipboardCopy,
  FolderOpen,
  GitCompareArrows,
  History,
  Loader2,
  Maximize2,
  Minimize2,
  Package,
  Paperclip,
  RotateCcw,
  Sparkles,
  Terminal,
  X,
} from "lucide-react";
import { api } from "../../lib/api";
import type { TaskItem, ToastTone } from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import type { DetailTabKey } from "./helpers";
import { TaskRecoveryPanel } from "./TaskRecoveryPanel";
import { ArtifactsTab } from "./detail/ArtifactsTab";
import { AttachmentsTab } from "./detail/AttachmentsTab";
import { DiffTab } from "./detail/DiffTab";
import { HistoryTab } from "./detail/HistoryTab";
import { LogTab } from "./detail/LogTab";

const DETAIL_TABS = [
  { key: "artifacts", label: "产物", icon: Package },
  { key: "diff", label: "代码变更", icon: GitCompareArrows },
  { key: "attachments", label: "附件", icon: Paperclip },
  { key: "history", label: "执行历史", icon: History },
  { key: "log", label: "运行日志", icon: Terminal },
] as const;

const CLOSE_DURATION_MS = 240;

export interface TaskDetailDrawerProps {
  task: TaskItem;
  initialTab: DetailTabKey;
  /** 触发打开时的点击坐标（用于弹出与关闭弹回连贯动画） */
  origin?: { x: number; y: number };
  onClose: () => void;
  onReview: (task: TaskItem) => void;
  onRerun?: (task: TaskItem) => void;
  onCopyAttachments: (task: TaskItem) => void;
  onDistillSop?: (task: TaskItem) => void;
  distillingSop?: boolean;
  notify: (message: string, tone?: ToastTone) => void;
}

export function TaskDetailDrawer({
  task,
  initialTab,
  origin,
  onClose,
  onReview,
  onRerun,
  onCopyAttachments,
  onDistillSop,
  distillingSop = false,
  notify,
}: TaskDetailDrawerProps) {
  const [tab, setTab] = useState<DetailTabKey>(initialTab);
  const [maximized, setMaximized] = useState(false);
  const [archiving, setArchiving] = useState(false);

  const handleArchiveToKnowledge = useCallback(async () => {
    if (archiving) return;
    setArchiving(true);
    try {
      const doc = await api.archiveTaskToKnowledge(task.id);
      notify(`已将交付结论沉淀至知识库「${doc.title}」`, "success");
    } catch (error) {
      notify(`沉淀知识库失败：${errText(error)}`, "error");
    } finally {
      setArchiving(false);
    }
  }, [archiving, notify, task.id]);
  const [phase, setPhase] = useState<"entering" | "open" | "closing">("entering");
  const [offset, setOffset] = useState<{ dx: number; dy: number }>({ dx: 0, dy: 0 });
  const panelRef = useRef<HTMLDivElement>(null);
  const closeTimerRef = useRef<number | null>(null);

  useEffect(() => {
    setTab(initialTab);
  }, [initialTab, task.id]);

  const computeOriginOffset = useCallback(() => {
    const el = panelRef.current;
    if (!el || !origin) return { dx: 0, dy: 24 };
    const rect = el.getBoundingClientRect();
    const centerX = rect.left + rect.width / 2;
    const centerY = rect.top + rect.height / 2;
    return {
      dx: origin.x - centerX,
      dy: origin.y - centerY,
    };
  }, [origin]);

  // 挂载首帧先停在点击按钮坐标处并缩小，下一帧以弹性曲线展开至独立浮动窗口
  useLayoutEffect(() => {
    const delta = computeOriginOffset();
    setOffset(delta);
    setPhase("entering");

    let raf2 = 0;
    const raf1 = window.requestAnimationFrame(() => {
      raf2 = window.requestAnimationFrame(() => {
        setPhase("open");
      });
    });
    return () => {
      window.cancelAnimationFrame(raf1);
      window.cancelAnimationFrame(raf2);
    };
  }, [computeOriginOffset, task.id]);

  useEffect(() => {
    return () => {
      if (closeTimerRef.current !== null) {
        window.clearTimeout(closeTimerRef.current);
      }
    };
  }, []);

  const requestClose = useCallback(() => {
    if (phase === "closing") return;
    setOffset(computeOriginOffset());
    setPhase("closing");
    closeTimerRef.current = window.setTimeout(() => {
      onClose();
    }, CLOSE_DURATION_MS);
  }, [computeOriginOffset, onClose, phase]);

  // Esc 快捷键平滑关闭并弹回点击处
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        requestClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [requestClose]);

  const isCollapsed = phase !== "open";
  const panelStyle: React.CSSProperties = {
    transform: isCollapsed
      ? `translate3d(${offset.dx}px, ${offset.dy}px, 0) scale(${phase === "closing" ? 0.06 : 0.1})`
      : "translate3d(0, 0, 0) scale(1)",
    opacity: isCollapsed ? 0 : 1,
    transition:
      phase === "open"
        ? "transform 340ms cubic-bezier(0.22, 1.12, 0.36, 1), opacity 220ms ease-out, width 220ms ease, height 220ms ease"
        : phase === "closing"
          ? `transform ${CLOSE_DURATION_MS}ms cubic-bezier(0.4, 0, 0.2, 1), opacity ${CLOSE_DURATION_MS - 30}ms ease-in`
          : "none",
    willChange: "transform, opacity",
  };

  return createPortal(
    <div
      className={cn(
        "fixed inset-0 z-50 flex items-center justify-center p-5 transition-opacity duration-200",
        phase === "open"
          ? "bg-slate-950/45 opacity-100 backdrop-blur-[2px]"
          : "bg-slate-950/0 opacity-0 backdrop-blur-0",
      )}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          requestClose();
        }
      }}
    >
      <div
        ref={panelRef}
        style={panelStyle}
        className={cn(
          "flex flex-col overflow-hidden rounded-2xl border border-white/15 bg-slate-950 shadow-[0_28px_80px_-16px_rgba(2,6,23,0.75)] ring-1 ring-white/5",
          maximized
            ? "h-[90vh] w-[95vw]"
            : "h-[min(78vh,740px)] w-[min(90vw,1080px)]",
        )}
      >
        <div className="flex h-11 shrink-0 items-center justify-between border-b border-white/10 bg-slate-900/90 px-4">
          <div className="flex min-w-0 items-center gap-3 text-xs text-slate-300">
            <div className="flex items-center gap-1.5 pr-1">
              <button
                type="button"
                onClick={requestClose}
                title="关闭并弹回"
                className="h-2.5 w-2.5 rounded-full bg-rose-500/85 transition hover:bg-rose-400"
              />
              <button
                type="button"
                onClick={() => setMaximized((v) => !v)}
                title={maximized ? "还原窗口大小" : "最大化窗口"}
                className="h-2.5 w-2.5 rounded-full bg-emerald-500/85 transition hover:bg-emerald-400"
              />
            </div>
            <span className="truncate font-medium text-slate-100">{task.title}</span>
            <span className="font-mono text-[10px] text-slate-500">
              {task.id.slice(0, 8)}
            </span>
            <div className="flex items-center rounded-lg bg-white/5 p-0.5">
              {DETAIL_TABS.filter(({ key }) => key !== "diff" || Boolean(task.workDir)).map(({ key, label, icon: Icon }) => (
                <button
                  key={key}
                  type="button"
                  onClick={() => setTab(key)}
                  className={cn(
                    "flex items-center gap-1 rounded-md px-2 py-1 text-[11px] transition",
                    tab === key
                      ? "bg-white/12 text-white shadow-sm"
                      : "text-slate-400 hover:text-slate-200",
                  )}
                >
                  <Icon size={12} /> {label}
                </button>
              ))}
            </div>
          </div>

          <div className="flex items-center gap-1.5">
            {task.status === "waiting_review" && !task.clarificationQuestion ? (
              <button
                type="button"
                onClick={() => {
                  requestClose();
                  onReview(task);
                }}
                className="flex items-center gap-1 rounded-md bg-violet-500/20 px-2 py-1 text-[11px] text-violet-200 transition hover:bg-violet-500/30"
              >
                <CheckCheck size={13} /> 审核
              </button>
            ) : null}
            {(task.status === "done" || task.status === "failed") &&
            !task.blocked &&
            !task.clarificationQuestion &&
            onRerun ? (
              <button
                type="button"
                onClick={() => {
                  requestClose();
                  onRerun(task);
                }}
                title="原地重新派发执行当前任务（保留原任务记录，不复制为新待办）"
                className="flex items-center gap-1 rounded-md bg-indigo-500/25 px-2 py-1 text-[11px] text-indigo-200 transition hover:bg-indigo-500/35"
              >
                <RotateCcw size={13} /> 重跑
              </button>
            ) : null}
            {task.status === "done" || (task.status === "waiting_review" && !task.clarificationQuestion) ? (
              <>
                {onDistillSop ? (
                  <button
                    type="button"
                    disabled={distillingSop}
                    onClick={() => onDistillSop(task)}
                    title="基于本任务描述、交付产物与验收记录，反向提炼为可复用的 SOP 流水线"
                    className="flex items-center gap-1 rounded-md bg-indigo-500/25 px-2 py-1 text-[11px] text-indigo-200 transition hover:bg-indigo-500/35 disabled:opacity-50"
                  >
                    {distillingSop ? (
                      <Loader2 size={13} className="animate-spin" />
                    ) : (
                      <Sparkles size={13} />
                    )}
                    提炼 SOP
                  </button>
                ) : null}
                <button
                  type="button"
                  disabled={archiving}
                  onClick={() => void handleArchiveToKnowledge()}
                  title="将本任务的 RESULT.md 交付结论沉淀为知识库文档，供后续同类任务自动召回"
                  className="flex items-center gap-1 rounded-md bg-teal-500/20 px-2 py-1 text-[11px] text-teal-200 transition hover:bg-teal-500/30 disabled:opacity-50"
                >
                  {archiving ? (
                    <Loader2 size={13} className="animate-spin" />
                  ) : (
                    <BookPlus size={13} />
                  )}
                  沉淀知识库
                </button>
              </>
            ) : null}
            {task.attachments.length > 0 ? (
              <button
                type="button"
                onClick={() => onCopyAttachments(task)}
                title="把附件文件复制到剪贴板，可直接粘进 CLI / AI 客户端"
                className="flex items-center gap-1 rounded-md px-2 py-1 text-[11px] text-slate-300 transition hover:bg-white/10 hover:text-white"
              >
                <ClipboardCopy size={13} /> 复制附件
              </button>
            ) : null}
            {task.outputDir ? (
              <button
                type="button"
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
              type="button"
              onClick={() => setMaximized((v) => !v)}
              className="rounded-md p-1 text-slate-400 transition hover:bg-white/10 hover:text-slate-200"
              title={maximized ? "还原窗口" : "最大化窗口"}
            >
              {maximized ? <Minimize2 size={14} /> : <Maximize2 size={14} />}
            </button>
            <button
              type="button"
              onClick={requestClose}
              className="rounded-md p-1 text-slate-400 transition hover:bg-white/10 hover:text-slate-200"
              title="关闭（Esc）"
            >
              <X size={15} />
            </button>
          </div>
        </div>

        {(task.status==="waiting_review"&&!task.clarificationQuestion||task.status==="done")&&!task.blocked&&tab==="artifacts"&&<div className="flex justify-end border-b bg-white px-4 py-1.5"><ConditionalDelivery key={task.id} id={task.id} waiting={task.status==="waiting_review"} onChanged={requestClose}/></div>}
        {task.status === "failed" && !task.blocked && (
          <TaskRecoveryPanel key={`${task.id}:${task.revision}`} task={task} notify={notify} onResolved={requestClose} />
        )}
        {tab === "artifacts" ? (
          <ArtifactsTab key={`artifacts-${task.id}`} taskId={task.id} notify={notify} />
        ) : null}
        {tab === "diff" ? (
          <DiffTab key={`diff-${task.id}`} taskId={task.id} notify={notify} />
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
    </div>,
    document.body,
  );
}
