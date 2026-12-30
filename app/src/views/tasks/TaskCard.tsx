import { memo } from "react";
import type { MouseEvent } from "react";
import {
  Bot,
  CheckCheck,
  ClipboardCopy,
  FolderOpen,
  FolderTree,
  History,
  Loader2,
  MessageSquareMore,
  Package,
  Paperclip,
  Pencil,
  Play,
  RotateCcw,
  Square,
  SquareCheck,
  Terminal,
  Trash2,
} from "lucide-react";
import type { DigitalEmployee, TaskItem } from "../../lib/types";
import { cn, TASK_STATUS_META } from "../../lib/utils";
import { ProgressBar } from "../../components/ui";
import { progressStage, workDirLabel } from "./helpers";
import type { DetailTabKey } from "./helpers";
import type { DependencySummary } from "./autonomyHelpers";
import { IconAction, TagChip } from "./TaskWidgets";

interface Props {
  task: TaskItem;
  toolName: string;
  toolMode?: string;
  employee?: DigitalEmployee;
  depSummary?: DependencySummary;
  downstreamCount?: number;
  busy: boolean;
  onDispatch: (task: TaskItem) => void;
  onRerun?: (task: TaskItem) => void;
  onAbort: (task: TaskItem) => void;
  onDelete: (task: TaskItem) => void;
  onEdit: (task: TaskItem) => void;
  onReview: (task: TaskItem) => void;
  onClarify?: (task: TaskItem) => void;
  onCompleteDesktop: (task: TaskItem) => void;
  onCopyAttachments: (task: TaskItem) => void;
  onOpenDetail: (task: TaskItem, tab: DetailTabKey, origin?: { x: number; y: number }) => void;
  onOpenOutputDir: (outputDir: string) => void;
}

export const TaskCard = memo(function TaskCard({
  task,
  toolName,
  toolMode,
  employee,
  depSummary,
  downstreamCount = 0,
  busy,
  onDispatch,
  onRerun,
  onAbort,
  onDelete,
  onEdit,
  onReview,
  onClarify,
  onCompleteDesktop,
  onCopyAttachments,
  onOpenDetail,
  onOpenOutputDir,
}: Props) {
  const meta = TASK_STATUS_META[task.status];
  const running = task.status === "running";
  const triggerDetail = (tab: DetailTabKey, event: MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    onOpenDetail(task, tab, {
      x: rect.left + rect.width / 2,
      y: rect.top + rect.height / 2,
    });
  };

  return (
    <div className="rounded-2xl border border-slate-200 bg-white p-4 shadow-sm transition hover:shadow-card">
      <div className="flex items-start gap-3">
        <span className={cn("mt-2 h-2 w-2 shrink-0 rounded-full", meta.dot)} />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="text-sm font-medium text-slate-900">{task.title}</h3>
            <span
              className={cn(
                "rounded-md px-1.5 py-0.5 text-[10px] font-medium ring-1 ring-inset",
                meta.badge,
              )}
            >
              {task.blocked==="cancelled"?"已取消":task.blocked==="pending_project"?"待确认项目":task.clarificationQuestion?"待回复":meta.label}
            </span>
            {employee ? (
              <span
                title={
                  employee.role
                    ? `${employee.name}（@${employee.handle}）· ${employee.role}`
                    : `${employee.name}（@${employee.handle}）`
                }
                className="inline-flex items-center gap-1 rounded-md bg-violet-50 px-1.5 py-0.5 text-[10px] font-medium text-violet-700 ring-1 ring-inset ring-violet-200"
              >
                <Bot size={10} className="shrink-0" />
                <span>{employee.name}</span>
                <span className="font-mono text-violet-500">@{employee.handle}</span>
              </span>
            ) : null}
            {task.autoRun ? (
              <span className="rounded-md bg-teal-50 px-1.5 py-0.5 text-[10px] font-medium text-teal-700 ring-1 ring-inset ring-teal-200">
                主动执行
              </span>
            ) : null}
            {(task.priority ?? 0) >= 2 ? (
              <span className="rounded-md bg-rose-50 px-1.5 py-0.5 text-[10px] font-medium text-rose-700 ring-1 ring-inset ring-rose-200">
                紧急
              </span>
            ) : (task.priority ?? 0) === 1 ? (
              <span className="rounded-md bg-amber-50 px-1.5 py-0.5 text-[10px] font-medium text-amber-700 ring-1 ring-inset ring-amber-200">
                高优先
              </span>
            ) : null}
            {task.verifyCmd ? (
              <span
                title={`自动验收：${task.verifyCmd}`}
                className="rounded-md bg-indigo-50 px-1.5 py-0.5 text-[10px] font-medium text-indigo-700 ring-1 ring-inset ring-indigo-200"
              >
                验收门禁
              </span>
            ) : null}
            {depSummary && depSummary.state !== "none" ? (
              <span
                title={
                  depSummary.state === "blocked_failed"
                    ? `前置任务失败阻塞：${depSummary.failedTitles.join("、")}`
                    : depSummary.state === "waiting"
                      ? `等待前置完成：${depSummary.waitingTitles.join("、")}`
                      : `全部 ${depSummary.total} 项前置依赖已完成`
                }
                className={cn(
                  "rounded-md px-1.5 py-0.5 text-[10px] font-medium ring-1 ring-inset",
                  depSummary.state === "blocked_failed"
                    ? "bg-rose-50 text-rose-700 ring-rose-200"
                    : depSummary.state === "waiting"
                      ? "bg-amber-50 text-amber-700 ring-amber-200"
                      : "bg-emerald-50 text-emerald-700 ring-emerald-200",
                )}
              >
                {depSummary.state === "blocked_failed"
                  ? "前置失败阻塞"
                  : depSummary.state === "waiting"
                    ? `等待前置 ${depSummary.doneCount}/${depSummary.total}`
                    : "前置已就绪"}
              </span>
            ) : (task.dependsOn?.length ?? 0) > 0 ? (
              <span className="rounded-md bg-slate-100 px-1.5 py-0.5 text-[10px] font-medium text-slate-600 ring-1 ring-inset ring-slate-200">
                依赖 {task.dependsOn?.length}
              </span>
            ) : null}
            {downstreamCount > 0 ? (
              <span
                title={`有 ${downstreamCount} 个下游任务依赖此任务`}
                className="rounded-md bg-sky-50 px-1.5 py-0.5 text-[10px] font-medium text-sky-700 ring-1 ring-inset ring-sky-200"
              >
                下游 {downstreamCount}
              </span>
            ) : null}
            {(task.retryCount ?? 0) > 0 || (task.maxRetries ?? 0) > 0 ? (
              <span className="rounded-md bg-slate-100 px-1.5 py-0.5 text-[10px] font-medium text-slate-600 ring-1 ring-inset ring-slate-200">
                重试 {task.retryCount ?? 0}/{task.maxRetries ?? 0}
              </span>
            ) : null}
            {task.tags.slice(0, 3).map((tag) => (
              <TagChip key={tag} name={tag} />
            ))}
            {task.tags.length > 3 ? (
              <span className="text-[10px] text-slate-400">
                +{task.tags.length - 3}
              </span>
            ) : null}
          </div>
          {task.description ? (
            <p className="mt-1 line-clamp-2 text-xs leading-5 text-slate-500">
              {task.description}
            </p>
          ) : null}
          {task.clarificationQuestion ? (
            <div className="mt-1.5 flex items-center justify-between gap-2 rounded-lg border border-amber-200 bg-amber-50 px-2.5 py-1.5 text-[11px] text-amber-900">
              <span className="inline-flex items-center gap-1.5">
                <MessageSquareMore size={12} className="shrink-0 text-amber-600" />
                AI 请求澄清：{task.clarificationQuestion}
              </span>
              {onClarify ? (
                <button
                  type="button"
                  onClick={() => onClarify(task)}
                  className="shrink-0 rounded bg-amber-600 px-2 py-0.5 text-[10.5px] font-medium text-white hover:bg-amber-700"
                >
                  回复并继续
                </button>
              ) : null}
            </div>
          ) : task.reviewNote ? (
            <p className="mt-1 rounded-md bg-amber-50/70 px-2 py-1 text-[11px] leading-4 text-amber-700">
              审核备注：{task.reviewNote}
            </p>
          ) : null}
          <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-slate-400">
            <span>工具：{toolName}</span>
            <span className="inline-flex min-w-0 items-center gap-1">
              <FolderTree size={11} className="shrink-0" />
              <span
                className="max-w-[240px] truncate"
                title={
                  task.workDir
                    ? "AI 以该目录为工作目录，可按任务修改其中的文件"
                    : "未指定本地工作目录（AI 只使用关联文档）"
                }
              >
                目录：{task.workDir ? workDirLabel(task.workDir) : "未指定"}
              </span>
            </span>
            <span>关联文档：{task.contextDocIds.length}</span>
            {task.attachments.length > 0 ? (
              <button
                type="button"
                onClick={(event) => triggerDetail("attachments", event)}
                title="查看任务附件"
                className="inline-flex items-center gap-1 text-slate-500 transition hover:text-indigo-600"
              >
                <Paperclip size={11} className="shrink-0" />
                附件：{task.attachments.length}
              </button>
            ) : null}
            <span>创建：{task.createdAt}</span>
            <span className="font-mono text-slate-300">{task.id.slice(0, 8)}</span>
          </div>
          {running || task.status === "waiting_review" ? (
            <div className="mt-3 flex items-center gap-2">
              <ProgressBar
                value={task.progress}
                color={task.status === "waiting_review" ? "bg-violet-500" : "bg-blue-500"}
              />
              <span className="w-32 shrink-0 text-right text-[11px] text-slate-500">
                {task.clarificationQuestion ? '等待回复' : progressStage(task, toolMode)} · {running?'参考进度 ':''}{task.progress}%
              </span>
            </div>
          ) : null}
        </div>
        <div className="flex shrink-0 flex-wrap items-center justify-end gap-0.5">
          {busy ? (
            <Loader2 size={16} className="mx-2 animate-spin text-indigo-500" />
          ) : running ? (
            <>
              {toolMode === "desktop" ? (
                // 桌面任务由外部应用执行，WorkSinan 无法 kill，只能让用户告知何时完成
                <IconAction
                  title="标记桌面执行完成"
                  onClick={() => onCompleteDesktop(task)}
                >
                  <SquareCheck size={15} />
                </IconAction>
              ) : null}
              <IconAction title="中止任务" onClick={() => onAbort(task)} danger>
                <Square size={15} />
              </IconAction>
            </>
          ) : task.blocked ? null : task.status === "failed" ? (
            <>
              {onRerun && !task.clarificationQuestion ? (
                <button
                  type="button"
                  className="flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white transition hover:bg-indigo-700"
                  onClick={() => onRerun(task)}
                >
                  <RotateCcw size={13} />
                  重跑
                </button>
              ) : null}
              <button
                type="button"
                className="rounded-lg bg-amber-600 px-3 py-1.5 text-xs font-medium text-white transition hover:bg-amber-700"
                onClick={(event) => triggerDetail("artifacts", event)}
              >
                核对与恢复
              </button>
            </>
          ) : task.status === "done" && onRerun && !task.clarificationQuestion ? (
            <button
              type="button"
              className="flex items-center gap-1 rounded-lg border border-indigo-200 bg-indigo-50 px-3 py-1.5 text-xs font-medium text-indigo-700 transition hover:bg-indigo-100"
              onClick={() => onRerun(task)}
            >
              <RotateCcw size={13} />
              重跑
            </button>
          ) : task.status === "todo" ? (
            <button
              type="button"
              className="flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs text-white transition hover:bg-indigo-700"
              onClick={() => onDispatch(task)}
            >
              <Play size={13} />
              立即派发
            </button>
          ) : null}
          {task.status === "waiting_review" && !task.clarificationQuestion ? (
            <button type="button" className="flex items-center gap-1 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs text-white" onClick={()=>onReview(task)}>
              <CheckCheck size={14}/>查看并验收
            </button>
          ) : null}
          <IconAction
            title="编辑任务"
            disabled={running || Boolean(task.blocked)}
            onClick={() => onEdit(task)}
          >
            <Pencil size={15} />
          </IconAction>
          {task.attachments.length > 0 ? (
            <IconAction
              title="复制附件到剪贴板（可直接粘进 CLI / AI 客户端）"
              onClick={() => onCopyAttachments(task)}
            >
              <ClipboardCopy size={15} />
            </IconAction>
          ) : null}
          <IconAction
            title="查看产物"
            onClick={(event) => triggerDetail("artifacts", event)}
          >
            <Package size={15} />
          </IconAction>
          <IconAction
            title="执行历史"
            onClick={(event) => triggerDetail("history", event)}
          >
            <History size={15} />
          </IconAction>
          <IconAction
            title="查看实时日志"
            onClick={(event) => triggerDetail("log", event)}
          >
            <Terminal size={15} />
          </IconAction>
          <IconAction
            title="打开产物目录"
            disabled={!task.outputDir}
            onClick={() => {
              if (task.outputDir) onOpenOutputDir(task.outputDir);
            }}
          >
            <FolderOpen size={15} />
          </IconAction>
          <IconAction title="删除任务" onClick={() => onDelete(task)} danger>
            <Trash2 size={15} />
          </IconAction>
        </div>
      </div>
    </div>
  );
});
