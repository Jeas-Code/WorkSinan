import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  CalendarDays,
  CheckCheck,
  FileText,
  FolderOpen,
  ListTodo,
  Loader2,
  Play,
  Plus,
  RefreshCw,
  Square,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { api } from "../lib/api";
import type {
  Bootstrap,
  DocumentItem,
  NewTaskInput,
  TaskItem,
  ToastTone,
  TaskLogEvent,
} from "../lib/types";
import {
  cn,
  errText,
  parseTags,
  TASK_STATUS_META,
} from "../lib/utils";
import {
  EmptyState,
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  ProgressBar,
  SecondaryButton,
  textareaClass,
  Toggle,
} from "../components/ui";

interface Props {
  bootstrap: Bootstrap;
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}

type FilterKey = "all" | "todo" | "running" | "waiting_review" | "closed";

const FILTERS: Array<{ key: FilterKey; label: string }> = [
  { key: "all", label: "全部" },
  { key: "todo", label: "待办" },
  { key: "running", label: "执行中" },
  { key: "waiting_review", label: "待审核" },
  { key: "closed", label: "已结束" },
];

function IconAction({
  title,
  onClick,
  children,
  danger,
  disabled,
}: {
  title: string;
  onClick: () => void;
  children: ReactNode;
  danger?: boolean;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      title={title}
      onClick={onClick}
      disabled={disabled}
      className={cn(
        "rounded-lg border border-transparent p-1.5 text-slate-400 transition hover:border-slate-200 hover:bg-slate-50",
        danger ? "hover:text-rose-500" : "hover:text-slate-700",
        disabled && "cursor-not-allowed opacity-40",
      )}
    >
      {children}
    </button>
  );
}

function matchesFilter(task: TaskItem, filter: FilterKey): boolean {
  if (filter === "all") return true;
  if (filter === "closed") return task.status === "done" || task.status === "failed";
  if (filter === "todo") return task.status === "todo" || task.status === "queued";
  return task.status === filter;
}

function progressStage(task: TaskItem, toolMode?: string): string {
  if (task.status === "waiting_review") {
    return toolMode === "desktop" ? "等待桌面产物" : "等待审核";
  }
  if (task.progress < 10) return "准备上下文";
  if (task.progress < 90) return "执行中";
  return "收尾中";
}

export default function TasksView({ bootstrap, notify }: Props) {
  const [tasks, setTasks] = useState<TaskItem[]>([]);
  const [documents, setDocuments] = useState<DocumentItem[]>([]);
  const [filter, setFilter] = useState<FilterKey>("all");
  const [showCreate, setShowCreate] = useState(false);
  const [logTask, setLogTask] = useState<TaskItem | null>(null);
  const [busyId, setBusyId] = useState("");
  const [loading, setLoading] = useState(true);

  const loadTasks = useCallback(async () => {
    try {
      const data = await api.listTasks();
      setTasks(data);
    } catch (error) {
      notify(`读取任务失败：${errText(error)}`, "error");
    } finally {
      setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    void loadTasks();
    api
      .listDocuments()
      .then(setDocuments)
      .catch(() => setDocuments([]));
  }, [loadTasks]);

  useEffect(() => {
    const subscriptions = [
      listen("tasks-changed", () => void loadTasks()),
      listen("task-updated", () => void loadTasks()),
      listen("task-output", () => void loadTasks()),
    ];
    return () => {
      subscriptions.forEach((p) => p.then((unlisten) => unlisten()));
    };
  }, [loadTasks]);

  const counts = useMemo(() => {
    const result: Record<FilterKey, number> = {
      all: tasks.length,
      todo: 0,
      running: 0,
      waiting_review: 0,
      closed: 0,
    };
    for (const task of tasks) {
      if (task.status === "todo" || task.status === "queued") result.todo += 1;
      else if (task.status === "running") result.running += 1;
      else if (task.status === "waiting_review") result.waiting_review += 1;
      else result.closed += 1;
    }
    return result;
  }, [tasks]);

  const visibleTasks = useMemo(
    () => tasks.filter((task) => matchesFilter(task, filter)),
    [tasks, filter],
  );

  const toolName = (key?: string | null) =>
    bootstrap.tools.find((tool) => tool.key === key)?.name ?? key ?? "未分配";

  const runAction = async (
    task: TaskItem,
    action: () => Promise<void>,
    successMessage?: string,
  ) => {
    setBusyId(task.id);
    try {
      await action();
      if (successMessage) notify(successMessage, "success");
      await loadTasks();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyId("");
    }
  };

  const handleDispatch = (task: TaskItem) => {
    if (!task.assignedTool) {
      notify("该任务还没有分配 AI 工具，请先创建时选择或重新创建任务", "error");
      return;
    }
    void runAction(
      task,
      () => api.dispatchTask(task.id, task.assignedTool),
      "任务已派发，正在后台执行",
    );
  };

  const handleAbort = (task: TaskItem) => {
    if (!window.confirm(`确定中止「${task.title}」吗？`)) return;
    void runAction(task, () => api.abortTask(task.id), "已发送中止指令");
  };

  const handleDelete = (task: TaskItem) => {
    if (!window.confirm(`确定删除任务「${task.title}」吗？产物文件不会被删除。`)) return;
    void runAction(task, () => api.deleteTask(task.id), "任务已删除");
  };

  return (
    <div className="flex h-full flex-col">
      <header className="border-b border-slate-200 bg-white/85 px-8 pb-4 pt-6 backdrop-blur">
        <div className="flex items-start justify-between gap-4">
          <div>
            <h1 className="text-xl font-semibold tracking-tight text-slate-900">任务工作台</h1>
            <p className="mt-1 text-xs text-slate-500">
              创建待办、挂载知识上下文，交给本地 AI 工具执行并审核产物
            </p>
          </div>
          <div className="flex items-center gap-2">
            <SecondaryButton onClick={() => void loadTasks()}>
              <RefreshCw size={14} /> 刷新
            </SecondaryButton>
            <PrimaryButton onClick={() => setShowCreate(true)}>
              <Plus size={15} /> 新建待办
            </PrimaryButton>
          </div>
        </div>
        <div className="mt-5 flex items-center gap-1">
          {FILTERS.map((item) => (
            <button
              key={item.key}
              onClick={() => setFilter(item.key)}
              className={cn(
                "flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs transition",
                filter === item.key
                  ? "bg-slate-900 font-medium text-white"
                  : "text-slate-500 hover:bg-slate-100 hover:text-slate-700",
              )}
            >
              {item.label}
              <span
                className={cn(
                  "rounded-full px-1.5 py-0.5 text-[10px]",
                  filter === item.key ? "bg-white/20" : "bg-slate-200/70 text-slate-500",
                )}
              >
                {counts[item.key]}
              </span>
            </button>
          ))}
        </div>
      </header>

      <div className="flex-1 space-y-3 overflow-y-auto px-8 py-6">
        {loading ? (
          <div className="flex justify-center py-20 text-slate-400">
            <Loader2 className="animate-spin" />
          </div>
        ) : visibleTasks.length === 0 ? (
          <EmptyState
            icon={<ListTodo size={22} />}
            title={filter === "all" ? "还没有任务" : "该分类下暂无任务"}
            description="新建一个待办，关联知识库或会议文档，再派发给本地的 AI CLI 或桌面工具。"
            action={
              <PrimaryButton onClick={() => setShowCreate(true)}>
                <Plus size={15} /> 新建待办
              </PrimaryButton>
            }
          />
        ) : (
          visibleTasks.map((task) => {
            const meta = TASK_STATUS_META[task.status];
            const running = task.status === "running";
            const busy = busyId === task.id;
            return (
              <div
                key={task.id}
                className="rounded-2xl border border-slate-200 bg-white p-4 shadow-sm transition hover:shadow-card"
              >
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
                        {meta.label}
                      </span>
                      {task.autoRun ? (
                        <span className="rounded-md bg-teal-50 px-1.5 py-0.5 text-[10px] font-medium text-teal-700 ring-1 ring-inset ring-teal-200">
                          主动执行
                        </span>
                      ) : null}
                    </div>
                    {task.description ? (
                      <p className="mt-1 line-clamp-2 text-xs leading-5 text-slate-500">
                        {task.description}
                      </p>
                    ) : null}
                    <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-slate-400">
                      <span>工具：{toolName(task.assignedTool)}</span>
                      <span>关联文档：{task.contextDocIds.length}</span>
                      <span>创建：{task.createdAt}</span>
                      <span className="font-mono text-slate-300">{task.id.slice(0, 8)}</span>
                    </div>
                    {running || task.status === "waiting_review" ? (
                      <div className="mt-3 flex items-center gap-2">
                        <ProgressBar
                          value={task.progress}
                          color={task.status === "waiting_review" ? "bg-violet-500" : "bg-blue-500"}
                        />
                        <span className="w-28 shrink-0 text-right text-[11px] text-slate-500">
                          {progressStage(
                            task,
                            bootstrap.tools.find((tool) => tool.key === task.assignedTool)?.mode,
                          )}{" "}
                          · {task.progress}%
                        </span>
                      </div>
                    ) : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-0.5">
                    {busy ? (
                      <Loader2 size={16} className="mx-2 animate-spin text-indigo-500" />
                    ) : running ? (
                      <IconAction title="中止任务" onClick={() => handleAbort(task)} danger>
                        <Square size={15} />
                      </IconAction>
                    ) : (
                      <IconAction title="派发 / 重新执行" onClick={() => handleDispatch(task)}>
                        <Play size={15} />
                      </IconAction>
                    )}
                    {task.status === "waiting_review" ? (
                      <IconAction
                        title="标记完成"
                        onClick={() =>
                          void runAction(
                            task,
                            () => api.updateTaskStatus(task.id, "done"),
                            "任务已完成",
                          )
                        }
                      >
                        <CheckCheck size={15} />
                      </IconAction>
                    ) : null}
                    <IconAction title="查看实时日志" onClick={() => setLogTask(task)}>
                      <Terminal size={15} />
                    </IconAction>
                    <IconAction
                      title="打开产物目录"
                      disabled={!task.outputDir}
                      onClick={() => {
                        if (!task.outputDir) return;
                        api.openOutputDir(task.outputDir).catch((error) =>
                          notify(errText(error), "error"),
                        );
                      }}
                    >
                      <FolderOpen size={15} />
                    </IconAction>
                    <IconAction title="删除任务" onClick={() => handleDelete(task)} danger>
                      <Trash2 size={15} />
                    </IconAction>
                  </div>
                </div>
              </div>
            );
          })
        )}
      </div>

      <CreateTaskModal
        open={showCreate}
        onClose={() => setShowCreate(false)}
        bootstrap={bootstrap}
        documents={documents}
        notify={notify}
        onCreated={() => void loadTasks()}
      />

      {logTask ? (
        <LogDrawer
          task={logTask}
          onClose={() => setLogTask(null)}
          notify={notify}
        />
      ) : null}
    </div>
  );
}

function CreateTaskModal({
  open,
  onClose,
  bootstrap,
  documents,
  notify,
  onCreated,
}: {
  open: boolean;
  onClose: () => void;
  bootstrap: Bootstrap;
  documents: DocumentItem[];
  notify: (message: string, tone?: ToastTone) => void;
  onCreated: () => void;
}) {
  const defaultTool = bootstrap.tools.find((tool) => tool.mode === "cli")?.key ?? "";
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [selectedDocs, setSelectedDocs] = useState<string[]>([]);
  const [tool, setTool] = useState(defaultTool);
  const [autoRun, setAutoRun] = useState(false);
  const [docQuery, setDocQuery] = useState("");
  const [submitting, setSubmitting] = useState<"create" | "dispatch" | "">("");

  useEffect(() => {
    if (!open) return;
    setTitle("");
    setDescription("");
    setSelectedDocs([]);
    setTool(defaultTool);
    setAutoRun(false);
    setDocQuery("");
    setSubmitting("");
  }, [open, defaultTool]);

  const filteredDocs = useMemo(() => {
    const query = docQuery.trim().toLowerCase();
    if (!query) return documents;
    return documents.filter(
      (doc) =>
        doc.title.toLowerCase().includes(query) ||
        doc.relPath.toLowerCase().includes(query) ||
        doc.tags.toLowerCase().includes(query),
    );
  }, [documents, docQuery]);

  const toggleDoc = (id: string) => {
    setSelectedDocs((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  };

  const submit = async (dispatchNow: boolean) => {
    if (!title.trim()) {
      notify("请填写任务标题", "error");
      return;
    }
    if (dispatchNow && !tool) {
      notify("请选择要派发的 AI 工具", "error");
      return;
    }
    setSubmitting(dispatchNow ? "dispatch" : "create");
    try {
      const input: NewTaskInput = {
        title: title.trim(),
        description: description.trim(),
        contextDocIds: selectedDocs,
        assignedTool: tool || null,
        autoRun,
      };
      const task = await api.createTask(input);
      if (dispatchNow) {
        await api.dispatchTask(task.id, tool);
      }
      notify(dispatchNow ? "任务已创建并派发" : "任务已创建", "success");
      onCreated();
      onClose();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSubmitting("");
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="新建待办"
      description="任务描述与勾选的文档会自动合并写入产物目录的上下文文件"
      width="max-w-3xl"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          <SecondaryButton
            onClick={() => void submit(false)}
            disabled={submitting !== ""}
          >
            {submitting === "create" ? <Loader2 size={13} className="animate-spin" /> : null}
            仅创建
          </SecondaryButton>
          <PrimaryButton
            onClick={() => void submit(true)}
            disabled={submitting !== "" || !tool}
          >
            {submitting === "dispatch" ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <Play size={13} />
            )}
            创建并派发
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-4">
        <Field label="任务标题">
          <input
            autoFocus
            value={title}
            onChange={(event) => setTitle(event.target.value)}
            placeholder="例如：整理首版需求清单并输出 PRD 草稿"
            className={inputClass}
          />
        </Field>
        <Field label="任务描述" hint="可选">
          <textarea
            value={description}
            onChange={(event) => setDescription(event.target.value)}
            placeholder="补充目标、约束、期望的产物形式…"
            className={textareaClass}
            rows={3}
          />
        </Field>

        <div>
          <div className="mb-1.5 flex items-center justify-between">
            <span className="text-xs font-medium text-slate-600">
              关联知识库 / 会议文档
            </span>
            <span className="text-[11px] text-slate-400">
              已选 {selectedDocs.length} 篇
            </span>
          </div>
          <input
            value={docQuery}
            onChange={(event) => setDocQuery(event.target.value)}
            placeholder="搜索标题、路径或标签…"
            className={cn(inputClass, "mb-2")}
          />
          <div className="max-h-52 overflow-y-auto rounded-xl border border-slate-200">
            {filteredDocs.length === 0 ? (
              <p className="px-3 py-6 text-center text-xs text-slate-400">
                没有可用的知识或会议文档
              </p>
            ) : (
              filteredDocs.map((doc) => {
                const checked = selectedDocs.includes(doc.id);
                return (
                  <button
                    key={doc.id}
                    type="button"
                    onClick={() => toggleDoc(doc.id)}
                    className={cn(
                      "flex w-full items-start gap-2.5 border-b border-slate-100 px-3 py-2.5 text-left transition last:border-b-0",
                      checked ? "bg-indigo-50/60" : "hover:bg-slate-50",
                    )}
                  >
                    <span
                      className={cn(
                        "mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded border text-[10px] text-white",
                        checked
                          ? "border-indigo-600 bg-indigo-600"
                          : "border-slate-300 bg-white",
                      )}
                    >
                      {checked ? "✓" : ""}
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="flex items-center gap-1.5">
                        {doc.docType === "knowledge" ? (
                          <FileText size={12} className="text-indigo-500" />
                        ) : (
                          <CalendarDays size={12} className="text-violet-500" />
                        )}
                        <span className="truncate text-xs font-medium text-slate-700">
                          {doc.title}
                        </span>
                      </span>
                      <span className="mt-0.5 flex items-center gap-2 truncate text-[10px] text-slate-400">
                        {doc.relPath}
                        {parseTags(doc.tags).length > 0
                          ? ` · ${parseTags(doc.tags).slice(0, 3).join(" / ")}`
                          : ""}
                      </span>
                    </span>
                  </button>
                );
              })
            )}
          </div>
        </div>

        <div className="grid grid-cols-2 gap-4">
          <Field label="执行工具">
            <select
              value={tool}
              onChange={(event) => setTool(event.target.value)}
              className={inputClass}
            >
              <option value="">暂不分配</option>
              <optgroup label="CLI（后台自动执行）">
                {bootstrap.tools
                  .filter((item) => item.mode === "cli")
                  .map((item) => (
                    <option key={item.key} value={item.key}>
                      {item.name}
                    </option>
                  ))}
              </optgroup>
              <optgroup label="桌面客户端（一键唤起）">
                {bootstrap.tools
                  .filter((item) => item.mode === "desktop")
                  .map((item) => (
                    <option key={item.key} value={item.key}>
                      {item.name}
                    </option>
                  ))}
              </optgroup>
            </select>
          </Field>
          <div className="flex flex-col justify-end pb-2">
            <Toggle
              checked={autoRun}
              onChange={setAutoRun}
              label="允许主动巡检自动执行（仅 CLI 工具）"
            />
          </div>
        </div>
      </div>
    </Modal>
  );
}

function LogDrawer({
  task,
  onClose,
  notify,
}: {
  task: TaskItem;
  onClose: () => void;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [text, setText] = useState("");
  const [loading, setLoading] = useState(true);
  const preRef = useRef<HTMLPreElement>(null);

  useEffect(() => {
    let active = true;
    setLoading(true);
    api
      .getTaskLog(task.id)
      .then((content) => {
        if (active) setText(content);
      })
      .catch((error) => notify(errText(error), "error"))
      .finally(() => {
        if (active) setLoading(false);
      });

    const unlisten = listen<TaskLogEvent>("task-log", (event) => {
      if (event.payload.taskId === task.id) {
        setText((prev) => `${prev}${event.payload.line}\n`);
      }
    });
    return () => {
      active = false;
      void unlisten.then((fn) => fn());
    };
  }, [task.id, notify]);

  useEffect(() => {
    const node = preRef.current;
    if (node) node.scrollTop = node.scrollHeight;
  }, [text]);

  return (
    <div className="fixed bottom-0 left-60 right-0 z-40 flex h-[44vh] flex-col border-t border-slate-800 bg-slate-950 shadow-2xl">
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-white/10 px-5">
        <div className="flex min-w-0 items-center gap-2 text-xs text-slate-300">
          <Terminal size={14} className="text-emerald-400" />
          <span className="truncate font-medium">实时日志 · {task.title}</span>
          <span className="font-mono text-[10px] text-slate-500">{task.id.slice(0, 8)}</span>
        </div>
        <div className="flex items-center gap-2">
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
            title="关闭日志"
          >
            <X size={15} />
          </button>
        </div>
      </div>
      <pre
        ref={preRef}
        className="terminal-scroll flex-1 overflow-auto whitespace-pre-wrap break-words px-5 py-3 font-mono text-[11.5px] leading-5 text-slate-300"
      >
        {loading ? "正在加载日志…" : text || "暂无日志输出"}
      </pre>
    </div>
  );
}
