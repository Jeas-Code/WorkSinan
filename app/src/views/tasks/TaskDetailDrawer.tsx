import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  CheckCheck,
  ClipboardCopy,
  FileText,
  FolderOpen,
  History,
  ImagePlus,
  Loader2,
  Package,
  Paperclip,
  RefreshCw,
  Terminal,
  X,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  ArtifactInfo,
  Attachment,
  TaskItem,
  TaskLogEvent,
  TaskRun,
  ToastTone,
} from "../../lib/types";
import { MarkdownView } from "../../components/Markdown";
import { cn, errText } from "../../lib/utils";
import { formatSize, runDuration } from "./helpers";
import type { DetailTabKey } from "./helpers";

const DETAIL_TABS = [
  { key: "artifacts", label: "产物", icon: Package },
  { key: "attachments", label: "附件", icon: Paperclip },
  { key: "history", label: "执行历史", icon: History },
  { key: "log", label: "运行日志", icon: Terminal },
] as const;

/** 单次在内存中保留的日志上限（约 512KB），避免长时间高吞吐任务撑爆前端渲染 */
const MAX_IN_MEMORY_LOG_CHARS = 512 * 1024;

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
  const [logText, setLogText] = useState("");
  const [loadingLog, setLoadingLog] = useState(true);
  const [artifacts, setArtifacts] = useState<ArtifactInfo[]>([]);
  const [artifactsTruncated, setArtifactsTruncated] = useState(false);
  const [artifactMaxFiles, setArtifactMaxFiles] = useState(0);
  const [loadingArtifacts, setLoadingArtifacts] = useState(false);
  const [selectedArtifact, setSelectedArtifact] = useState<string | null>(null);
  const [artifactText, setArtifactText] = useState("");
  const [artifactError, setArtifactError] = useState("");
  const [runs, setRuns] = useState<TaskRun[]>([]);
  const [loadingRuns, setLoadingRuns] = useState(false);
  const [attachmentPreview, setAttachmentPreview] = useState<{
    id: string;
    text: string;
    error?: string;
  } | null>(null);
  const preRef = useRef<HTMLPreElement>(null);

  useEffect(() => {
    setTab(initialTab);
  }, [initialTab, task.id]);

  // 高频日志流按动画帧合并刷入，避免 CLI 每秒数百行输出时触发同步重渲染风暴
  useEffect(() => {
    if (tab !== "log") return;
    let active = true;
    let pendingLines: string[] = [];
    let rafId: number | null = null;

    const flushPending = () => {
      rafId = null;
      if (!active || pendingLines.length === 0) return;
      const chunk = `${pendingLines.join("\n")}\n`;
      pendingLines = [];
      setLogText((prev) => {
        const next = `${prev}${chunk}`;
        if (next.length > MAX_IN_MEMORY_LOG_CHARS) {
          return `…（日志较长，前端仅保留末尾内容，完整日志请查看产物目录 run.log）\n${next.slice(-MAX_IN_MEMORY_LOG_CHARS)}`;
        }
        return next;
      });
    };

    setLoadingLog(true);
    api
      .getTaskLog(task.id)
      .then((content) => {
        if (!active) return;
        const trimmed =
          content.length > MAX_IN_MEMORY_LOG_CHARS
            ? `…（日志较长，前端仅保留末尾内容，完整日志请查看产物目录 run.log）\n${content.slice(-MAX_IN_MEMORY_LOG_CHARS)}`
            : content;
        setLogText(trimmed);
      })
      .catch((error) => notify(errText(error), "error"))
      .finally(() => {
        if (active) setLoadingLog(false);
      });

    const unlisten = listen<TaskLogEvent>("task-log", (event) => {
      if (event.payload.taskId !== task.id) return;
      pendingLines.push(event.payload.line);
      if (rafId === null) {
        rafId = window.requestAnimationFrame(flushPending);
      }
    });

    return () => {
      active = false;
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      pendingLines = [];
      void unlisten.then((fn) => fn());
    };
  }, [tab, task.id, notify]);

  const loadArtifacts = useCallback(
    async (active: () => boolean = () => true) => {
      setLoadingArtifacts(true);
      try {
        const listing = await api.listTaskArtifacts(task.id);
        if (!active()) return;
        setArtifacts(listing.items);
        setArtifactsTruncated(listing.truncated);
        setArtifactMaxFiles(listing.maxFiles);
        setSelectedArtifact((prev) => {
          if (prev && listing.items.some((item) => item.relPath === prev)) return prev;
          return listing.items[0]?.relPath ?? null;
        });
      } catch (error) {
        notify(errText(error), "error");
      } finally {
        if (active()) setLoadingArtifacts(false);
      }
    },
    [task.id, notify],
  );

  useEffect(() => {
    if (tab !== "artifacts") return;
    let active = true;
    void loadArtifacts(() => active);
    return () => {
      active = false;
    };
  }, [tab, loadArtifacts]);

  useEffect(() => {
    if (tab !== "history") return;
    let active = true;
    setLoadingRuns(true);
    api
      .listTaskRuns(task.id)
      .then((data) => {
        if (active) setRuns(data);
      })
      .catch((error) => notify(errText(error), "error"))
      .finally(() => {
        if (active) setLoadingRuns(false);
      });
    return () => {
      active = false;
    };
  }, [tab, task.id, notify]);

  useEffect(() => {
    if (!selectedArtifact) {
      setArtifactText("");
      setArtifactError("");
      return;
    }
    let active = true;
    setArtifactText("");
    setArtifactError("");
    api
      .readTaskArtifact(task.id, selectedArtifact)
      .then((text) => {
        if (active) setArtifactText(text);
      })
      .catch((error) => {
        if (active) setArtifactError(errText(error));
      });
    return () => {
      active = false;
    };
  }, [task.id, selectedArtifact]);

  useEffect(() => {
    if (tab !== "log") return;
    const node = preRef.current;
    if (node) node.scrollTop = node.scrollHeight;
  }, [logText, tab]);

  const artifact = artifacts.find((item) => item.relPath === selectedArtifact);

  const openAttachmentPreview = async (attachment: Attachment) => {
    if (attachmentPreview?.id === attachment.id) {
      setAttachmentPreview(null);
      return;
    }
    setAttachmentPreview({ id: attachment.id, text: "" });
    try {
      const text = await api.readTaskAttachment(task.id, attachment.id);
      setAttachmentPreview({ id: attachment.id, text });
    } catch (error) {
      setAttachmentPreview({ id: attachment.id, text: "", error: errText(error) });
    }
  };

  const previewAttachment = task.attachments.find(
    (item) => item.id === attachmentPreview?.id,
  );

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

      {tab === "attachments" ? (
        <div className="flex min-h-0 flex-1">
          <aside className="flex w-64 shrink-0 flex-col border-r border-white/10">
            <div className="flex items-center justify-between border-b border-white/10 px-4 py-1.5">
              <span className="text-[10.5px] uppercase tracking-wide text-slate-500">
                任务附件
              </span>
              <span className="text-[10px] text-slate-600">
                {task.attachments.length} 个
              </span>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto py-2">
              {task.attachments.length === 0 ? (
                <p className="px-4 py-6 text-center text-[11px] leading-5 text-slate-500">
                  还没有附件。编辑任务后可在描述下方拖拽或粘贴图片、文件。
                </p>
              ) : (
                task.attachments.map((item) => (
                  <button
                    key={item.id}
                    onClick={() => void openAttachmentPreview(item)}
                    className={cn(
                      "flex w-full items-center gap-2 px-4 py-2 text-left transition",
                      attachmentPreview?.id === item.id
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
            ) : attachmentPreview?.error ? (
              <p className="text-xs text-amber-400">{attachmentPreview.error}</p>
            ) : !attachmentPreview?.text ? (
              <p className="text-xs text-slate-500">正在加载附件…</p>
            ) : previewAttachment.kind === "image" ? (
              <img
                src={attachmentPreview.text}
                alt={previewAttachment.name}
                className="max-h-[calc(52vh-120px)] max-w-full rounded-lg border border-white/10 bg-white/5"
              />
            ) : (
              <pre className="whitespace-pre-wrap break-words font-mono text-[11.5px] leading-5 text-slate-300">
                {attachmentPreview.text}
              </pre>
            )}
          </section>
        </div>
      ) : null}

      {tab === "log" ? (
        <pre
          ref={preRef}
          className="terminal-scroll flex-1 overflow-auto whitespace-pre-wrap break-words px-5 py-3 font-mono text-[11.5px] leading-5 text-slate-300"
        >
          {loadingLog ? "正在加载日志…" : logText || "暂无日志输出"}
        </pre>
      ) : null}

      {tab === "artifacts" ? (
        <div className="flex min-h-0 flex-1">
          <aside className="flex w-60 shrink-0 flex-col border-r border-white/10">
            <div className="flex items-center justify-between border-b border-white/10 px-4 py-1.5">
              <span className="text-[10.5px] uppercase tracking-wide text-slate-500">
                产物文件
              </span>
              <button
                onClick={() => void loadArtifacts()}
                disabled={loadingArtifacts}
                title="刷新产物列表"
                className="rounded-md p-1 text-slate-500 transition hover:bg-white/10 hover:text-slate-200 disabled:opacity-50"
              >
                <RefreshCw size={12} className={loadingArtifacts ? "animate-spin" : ""} />
              </button>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto py-2">
              {loadingArtifacts ? (
                <div className="flex justify-center py-6 text-slate-500">
                  <Loader2 size={16} className="animate-spin" />
                </div>
              ) : artifacts.length === 0 ? (
                <p className="px-4 py-6 text-center text-[11px] text-slate-500">
                  暂无产物文件
                </p>
              ) : (
                <>
                  {artifacts.map((item) => (
                    <button
                      key={item.relPath}
                      onClick={() => setSelectedArtifact(item.relPath)}
                      className={cn(
                        "flex w-full items-center gap-2 px-4 py-2 text-left transition",
                        selectedArtifact === item.relPath
                          ? "bg-white/10 text-slate-100"
                          : "text-slate-400 hover:bg-white/5 hover:text-slate-200",
                      )}
                    >
                      <FileText size={13} className="shrink-0" />
                      <span className="min-w-0 flex-1 truncate text-[11.5px]">
                        {item.name}
                      </span>
                      <span className="shrink-0 text-[10px] text-slate-600">
                        {formatSize(item.size)}
                      </span>
                    </button>
                  ))}
                  {artifactsTruncated ? (
                    <p className="mx-3 mt-2 rounded-md bg-amber-500/10 px-2.5 py-2 text-[10.5px] leading-4 text-amber-300/90 ring-1 ring-inset ring-amber-500/20">
                      仅显示前 {artifacts.length} 个文件
                      {artifactMaxFiles ? `（上限 ${artifactMaxFiles} 个 / 3 层目录）` : ""}
                      ，目录里还有更多内容，请用「打开产物目录」查看完整列表。
                    </p>
                  ) : null}
                </>
              )}
            </div>
          </aside>
          <section className="min-w-0 flex-1 overflow-y-auto bg-slate-900/60 px-6 py-4">
            {artifactError ? (
              <p className="text-xs text-amber-400">{artifactError}</p>
            ) : !selectedArtifact ? (
              <p className="text-xs text-slate-500">选择左侧产物进行预览</p>
            ) : artifact?.kind === "markdown" ? (
              <div className="markdown-body rounded-xl bg-white px-5 py-4">
                <MarkdownView content={artifactText} />
              </div>
            ) : artifact?.kind === "image" ? (
              artifactText ? (
                <img
                  src={artifactText}
                  alt={artifact.name}
                  className="max-h-[calc(52vh-120px)] max-w-full rounded-lg border border-white/10 bg-white/5"
                />
              ) : (
                <p className="text-xs text-slate-500">正在加载图片…</p>
              )
            ) : (
              <pre className="whitespace-pre-wrap break-words font-mono text-[11.5px] leading-5 text-slate-300">
                {artifactText || "正在加载…"}
              </pre>
            )}
          </section>
        </div>
      ) : null}

      {tab === "history" ? (
        <div className="min-h-0 flex-1 overflow-auto px-5 py-3">
          {loadingRuns ? (
            <div className="flex justify-center py-6 text-slate-500">
              <Loader2 size={16} className="animate-spin" />
            </div>
          ) : runs.length === 0 ? (
            <p className="py-6 text-center text-[11px] text-slate-500">
              该任务还没有执行记录
            </p>
          ) : (
            <table className="w-full min-w-[760px] text-left text-[11.5px]">
              <thead className="text-[10.5px] uppercase tracking-wide text-slate-500">
                <tr>
                  <th className="px-2 py-2 font-medium">#</th>
                  <th className="px-2 py-2 font-medium">工具</th>
                  <th className="px-2 py-2 font-medium">模式</th>
                  <th className="px-2 py-2 font-medium">PID</th>
                  <th className="px-2 py-2 font-medium">退出码</th>
                  <th className="px-2 py-2 font-medium">开始</th>
                  <th className="px-2 py-2 font-medium">结束</th>
                  <th className="px-2 py-2 font-medium">耗时</th>
                </tr>
              </thead>
              <tbody>
                {runs.map((run) => (
                  <tr key={run.id} className="border-t border-white/5 text-slate-400">
                    <td className="px-2 py-2 font-mono">{run.id}</td>
                    <td className="px-2 py-2">{run.toolKey ?? "—"}</td>
                    <td className="px-2 py-2">{run.mode ?? "—"}</td>
                    <td className="px-2 py-2 font-mono">{run.pid ?? "—"}</td>
                    <td
                      className={cn(
                        "px-2 py-2 font-mono",
                        run.exitCode === 0
                          ? "text-emerald-400"
                          : run.exitCode === null
                            ? "text-slate-500"
                            : "text-rose-400",
                      )}
                    >
                      {run.exitCode ?? "运行中"}
                    </td>
                    <td className="whitespace-nowrap px-2 py-2">{run.startedAt ?? "—"}</td>
                    <td className="whitespace-nowrap px-2 py-2">{run.finishedAt ?? "—"}</td>
                    <td className="px-2 py-2">{runDuration(run)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      ) : null}
    </div>
  );
}
