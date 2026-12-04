import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  ClipboardEvent as ReactClipboardEvent,
  DragEvent as ReactDragEvent,
  ReactNode,
} from "react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  CalendarDays,
  CheckCheck,
  ClipboardCopy,
  FileText,
  FolderOpen,
  FolderSearch,
  FolderTree,
  History,
  ImagePlus,
  ListTodo,
  Loader2,
  Package,
  Paperclip,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Search,
  Square,
  SquareCheck,
  Tag as TagIcon,
  Tags,
  Terminal,
  Trash2,
  X,
  XCircle,
} from "lucide-react";
import { api } from "../lib/api";
import type {
  ArtifactInfo,
  Attachment,
  AttachmentInput,
  Bootstrap,
  DocumentItem,
  NewTaskInput,
  TagInfo,
  TaskItem,
  TaskStatusCounts,
  TaskRun,
  ToastTone,
  TaskLogEvent,
} from "../lib/types";
import { MarkdownView } from "../components/Markdown";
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

type FilterKey = "all" | "todo" | "running" | "waiting_review" | "closed" | "failed";

const FILTERS: Array<{ key: FilterKey; label: string }> = [
  { key: "all", label: "全部" },
  { key: "todo", label: "待办" },
  { key: "running", label: "执行中" },
  { key: "waiting_review", label: "待审核" },
  { key: "closed", label: "已完成" },
  // 失败是独立结局，不能并进已完成，否则用户会以为这些任务已经干完了
  { key: "failed", label: "失败" },
];

type GroupKey = "date" | "tag" | "workdir" | "none";

const GROUP_OPTIONS: Array<{ key: GroupKey; label: string }> = [
  { key: "date", label: "按日期" },
  { key: "tag", label: "按标签" },
  { key: "workdir", label: "按目录" },
  { key: "none", label: "不分组" },
];

/** 未打标签的任务在「按标签」分组下的兜底分组 */
const UNTAGGED_KEY = "__untagged__";

/** 未指定本地工作目录的任务在「按目录」分组下的兜底分组 */
const NO_WORK_DIR_KEY = "__no_work_dir__";

/** 目录名只展示最后一段，完整路径放在 title 里，避免卡片被长路径撑开 */
function workDirLabel(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || path;
}

const WORK_DIR_HISTORY_KEY = "worksinan.workDirHistory";
const WORK_DIR_HISTORY_MAX = 8;

/** 工作目录历史只存在本机，换机器不共享；读坏数据时退化成空列表 */
function readWorkDirHistory(): string[] {
  try {
    const raw = window.localStorage.getItem(WORK_DIR_HISTORY_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((item): item is string => typeof item === "string" && item.trim() !== "")
      .map((item) => item.trim())
      .slice(0, WORK_DIR_HISTORY_MAX);
  } catch {
    return [];
  }
}

function writeWorkDirHistory(list: string[]) {
  try {
    window.localStorage.setItem(WORK_DIR_HISTORY_KEY, JSON.stringify(list));
  } catch {
    // 本地存储不可用时只是少了历史列表，不影响任务本身
  }
}

/** 最近使用过的目录提到最前，重复项不追加 */
function rememberWorkDir(path: string): string[] {
  const value = path.trim();
  if (!value) return readWorkDirHistory();
  const next = [
    value,
    ...readWorkDirHistory().filter((item) => item !== value),
  ].slice(0, WORK_DIR_HISTORY_MAX);
  writeWorkDirHistory(next);
  return next;
}

/** 任务列表里出现过的目录也并入历史，升级前用过的目录同样可选 */
function mergeWorkDirHistory(paths: string[]): string[] {
  const current = readWorkDirHistory();
  const seen = new Set(current);
  const appended = paths
    .map((path) => path.trim())
    .filter((path) => {
      if (!path || seen.has(path)) return false;
      seen.add(path);
      return true;
    });
  if (appended.length === 0) return current;
  const next = [...current, ...appended].slice(0, WORK_DIR_HISTORY_MAX);
  writeWorkDirHistory(next);
  return next;
}

/**
 * 标签颜色由名称哈希决定：刷新、换机器都保持同色，也不需要把色值存进数据库。
 */
const TAG_COLORS = [
  "bg-indigo-50 text-indigo-700 ring-indigo-200",
  "bg-emerald-50 text-emerald-700 ring-emerald-200",
  "bg-amber-50 text-amber-700 ring-amber-200",
  "bg-sky-50 text-sky-700 ring-sky-200",
  "bg-rose-50 text-rose-700 ring-rose-200",
  "bg-violet-50 text-violet-700 ring-violet-200",
  "bg-teal-50 text-teal-700 ring-teal-200",
  "bg-orange-50 text-orange-700 ring-orange-200",
];

function tagColorClass(name: string): string {
  let hash = 0;
  for (let i = 0; i < name.length; i += 1) {
    hash = (hash * 31 + name.charCodeAt(i)) >>> 0;
  }
  return TAG_COLORS[hash % TAG_COLORS.length];
}

function TagChip({ name, className }: { name: string; className?: string }) {
  return (
    <span
      className={cn(
        "inline-flex max-w-[10rem] items-center truncate rounded-md px-1.5 py-0.5 text-[10px] font-medium ring-1 ring-inset",
        tagColorClass(name),
        className,
      )}
      title={name}
    >
      {name}
    </span>
  );
}

/** 把 `2026-12-04` 转成「今天 · 12月4日」这类更好读的分组标题 */
function formatDayLabel(day: string): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day);
  if (!match) return day || "未知日期";
  const year = Number(match[1]);
  const month = Number(match[2]);
  const date = Number(match[3]);
  const target = new Date(year, month - 1, date);
  const now = new Date();
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const diffDays = Math.round((today.getTime() - target.getTime()) / 86400000);
  const short = `${month}月${date}日`;
  if (diffDays === 0) return `今天 · ${short}`;
  if (diffDays === 1) return `昨天 · ${short}`;
  if (diffDays > 1 && diffDays < 7) {
    const weekday = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"][target.getDay()];
    return `${weekday} · ${short}`;
  }
  return year === now.getFullYear() ? short : `${year}年${short}`;
}

/** 与后端 db::TASK_TAG_MAX / db::TAG_MAX_LEN 保持一致 */
const TASK_TAG_MAX = 6;
const TAG_NAME_MAX = 16;

interface TaskGroup {
  key: string;
  label: string;
  tasks: TaskItem[];
  /** 分组标题的补充说明，例如工作目录的完整路径 */
  hint?: string;
}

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

function progressStage(task: TaskItem, toolMode?: string): string {
  if (task.status === "waiting_review") {
    return "等待审核";
  }
  // 桌面任务在外部应用里执行：刚派发时处于「等待接手」，之后由 AI 的 MCP 上报
  // 或产物落盘兜底推进真实进度，不再固定停在 50%
  if (toolMode === "desktop") {
    if (task.progress < 15) return "等待接手";
    if (task.progress < 90) return "桌面工具执行中";
    return "收尾中";
  }
  if (task.progress < 10) return "准备上下文";
  if (task.progress < 90) return "执行中";
  return "收尾中";
}

/** 待上传附件：文件选择器给路径，粘贴 / 拖拽给 base64 内容 */
interface PendingAttachment {
  key: string;
  name: string;
  size: number;
  path?: string;
  dataBase64?: string;
  /** 图片的 data URL，用于落库前的缩略图预览 */
  preview?: string;
}

/** 附件上限与后端 attachments::MAX_ATTACHMENT_BYTES 保持一致 */
const ATTACHMENT_MAX_BYTES = 50 * 1024 * 1024;

function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || path;
}

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error ?? new Error("读取文件失败"));
    reader.readAsDataURL(file);
  });
}

/** 附件小卡片：图片显示缩略图，其它显示回形针 */
function AttachmentPill({
  name,
  kind,
  size,
  preview,
  onRemove,
  onPreview,
  onCopy,
}: {
  name: string;
  kind?: string;
  size?: number;
  preview?: string;
  onRemove?: () => void;
  onPreview?: () => void;
  onCopy?: () => void;
}) {
  const clickable = Boolean(onPreview ?? onCopy);
  return (
    <span className="group inline-flex max-w-[15rem] items-center gap-1.5 rounded-lg border border-slate-200 bg-white py-1 pl-1 pr-1.5 text-[11px] text-slate-600">
      {preview ? (
        <img src={preview} alt={name} className="h-7 w-7 rounded object-cover" />
      ) : (
        <span className="flex h-7 w-7 items-center justify-center rounded bg-slate-50 text-slate-400">
          {kind === "image" ? <ImagePlus size={13} /> : <Paperclip size={13} />}
        </span>
      )}
      <button
        type="button"
        onClick={onPreview ?? onCopy}
        disabled={!clickable}
        title={preview ? name : `${name}${size ? ` · ${formatSize(size)}` : ""}`}
        className={cn(
          "max-w-[9rem] truncate text-left",
          clickable ? "hover:text-indigo-600" : "cursor-default",
        )}
      >
        {name}
      </button>
      {onCopy ? (
        <button
          type="button"
          onClick={onCopy}
          title="复制该附件到剪贴板"
          className="shrink-0 rounded p-0.5 text-slate-300 transition hover:text-slate-600"
        >
          <ClipboardCopy size={12} />
        </button>
      ) : null}
      {onRemove ? (
        <button
          type="button"
          onClick={onRemove}
          title="移除附件"
          className="shrink-0 rounded p-0.5 text-slate-300 transition hover:text-rose-500"
        >
          <X size={12} />
        </button>
      ) : null}
    </span>
  );
}

export default function TasksView({ bootstrap, notify }: Props) {
  const [tasks, setTasks] = useState<TaskItem[]>([]);
  const [documents, setDocuments] = useState<DocumentItem[]>([]);
  const [filter, setFilter] = useState<FilterKey>("all");
  const [keyword, setKeyword] = useState("");
  const [total, setTotal] = useState(0);
  const [counts, setCounts] = useState<TaskStatusCounts>({
    all: 0,
    todo: 0,
    running: 0,
    waiting_review: 0,
    closed: 0,
    failed: 0,
  });
  // 每页条数固定：调大只会拖慢首屏，需要更多时用「加载更多」按页追加
  const pageSize = 50;
  const [loadingMore, setLoadingMore] = useState(false);
  const [showCreate, setShowCreate] = useState(false);
  const [editTask, setEditTask] = useState<TaskItem | null>(null);
  const [detail, setDetail] = useState<{
    task: TaskItem;
    tab: "artifacts" | "attachments" | "history" | "log";
  } | null>(null);
  const [reviewTarget, setReviewTarget] = useState<TaskItem | null>(null);
  const [desktopTarget, setDesktopTarget] = useState<TaskItem | null>(null);
  const [busyId, setBusyId] = useState("");
  const [loading, setLoading] = useState(true);
  const [tagOptions, setTagOptions] = useState<TagInfo[]>([]);
  const [groupBy, setGroupBy] = useState<GroupKey>(() => {
    const saved = window.localStorage.getItem("worksinan.taskGroup");
    return saved === "tag" || saved === "workdir" || saved === "none" ? saved : "date";
  });

  useEffect(() => {
    window.localStorage.setItem("worksinan.taskGroup", groupBy);
  }, [groupBy]);

  const loadTags = useCallback(async () => {
    try {
      setTagOptions(await api.listTags());
    } catch {
      // 标签读取失败不该挡住任务列表，退化成「无标签」即可
      setTagOptions([]);
    }
  }, []);

  useEffect(() => {
    void loadTags();
  }, [loadTags]);

  // 用 ref 持有最新查询条件，避免 listen 回调闭包拿到旧值
  const queryRef = useRef({ filter, keyword, pageSize });
  queryRef.current = { filter, keyword, pageSize };
  const loadedRef = useRef(0);
  loadedRef.current = tasks.length;
  // 请求序号：快速切换筛选 / 连续输入关键词时，只认最后一次请求的结果，
  // 否则先发出的慢请求可能后到达，把界面刷成过期的列表。
  const requestSeq = useRef(0);

  const loadTasks = useCallback(
    async (options: { append?: boolean; size?: number } = {}) => {
      const { filter: currentFilter, keyword: currentKeyword } = queryRef.current;
      const limit = options.size ?? queryRef.current.pageSize;
      const offset = options.append ? loadedRef.current : 0;
      const seq = ++requestSeq.current;
      try {
        const page = await api.listTasks({
          keyword: currentKeyword.trim() || undefined,
          status: currentFilter === "all" ? undefined : currentFilter,
          limit,
          offset,
        });
        if (seq !== requestSeq.current) return;
        setTotal(page.total);
        setCounts(page.statusCounts);
        mergeWorkDirHistory(
          page.workDirs
            .map((item) => item.path)
            .filter((path): path is string => Boolean(path)),
        );
        setTasks((prev) => {
          if (!options.append) return page.items;
          const seen = new Set(prev.map((task) => task.id));
          return [...prev, ...page.items.filter((task) => !seen.has(task.id))];
        });
      } catch (error) {
        if (seq !== requestSeq.current) return;
        notify(`读取任务失败：${errText(error)}`, "error");
      } finally {
        if (seq === requestSeq.current) {
          setLoading(false);
          setLoadingMore(false);
        }
      }
    },
    [notify],
  );

  // 关键词防抖：逐字符请求会打断输入，也会让列表反复闪烁
  useEffect(() => {
    const timer = window.setTimeout(() => {
      void loadTasks();
    }, keyword ? 250 : 0);
    return () => window.clearTimeout(timer);
  }, [loadTasks, filter, keyword]);

  useEffect(() => {
    api
      .listDocuments()
      .then(setDocuments)
      .catch(() => setDocuments([]));
  }, []);

  const reloadDocuments = useCallback(async () => {
    try {
      setDocuments(await api.listDocuments());
    } catch {
      // 文档列表读取失败不影响任务列表，保持旧数据即可
    }
  }, []);

  useEffect(() => {
    const subscriptions = [
      listen("tasks-changed", () => void loadTasks()),
      listen("task-updated", () => void loadTasks()),
      listen("task-output", () => void loadTasks()),
      listen("tags-changed", () => void loadTags()),
    ];
    return () => {
      subscriptions.forEach((p) => p.then((unlisten) => unlisten()));
    };
  }, [loadTasks, loadTags]);

  // 计数来自后端全量统计：只数当前页会让用户误以为任务丢了
  const visibleTasks = tasks;

  /**
   * 分组只对「已加载的这一批」生效：日期分组下任务本身按创建时间倒序返回，
   * 所以日期段天然连续；标签分组下任务只归入首个标签，目录分组按任务选定的本地目录归类。
   */
  const groups = useMemo<TaskGroup[]>(() => {
    if (groupBy === "none" || visibleTasks.length === 0) return [];
    if (groupBy === "date") {
      const buckets = new Map<string, TaskItem[]>();
      for (const task of visibleTasks) {
        const day = (task.createdAt || "").slice(0, 10);
        const list = buckets.get(day);
        if (list) list.push(task);
        else buckets.set(day, [task]);
      }
      return [...buckets.entries()].map(([day, items]) => ({
        key: `day-${day || "unknown"}`,
        label: formatDayLabel(day),
        tasks: items,
      }));
    }
    if (groupBy === "workdir") {
      const buckets = new Map<string, TaskItem[]>();
      for (const task of visibleTasks) {
        const key = task.workDir?.trim() || NO_WORK_DIR_KEY;
        const list = buckets.get(key);
        if (list) list.push(task);
        else buckets.set(key, [task]);
      }
      return [...buckets.entries()]
        .sort((a, b) => {
          if (a[0] === NO_WORK_DIR_KEY) return 1;
          if (b[0] === NO_WORK_DIR_KEY) return -1;
          return b[1].length - a[1].length || a[0].localeCompare(b[0], "zh-CN");
        })
        .map(([key, items]) => ({
          key: `workdir-${key}`,
          label: key === NO_WORK_DIR_KEY ? "未指定目录" : workDirLabel(key),
          hint: key === NO_WORK_DIR_KEY ? undefined : key,
          tasks: items,
        }));
    }
    const buckets = new Map<string, TaskItem[]>();
    for (const task of visibleTasks) {
      const key = task.tags && task.tags.length > 0 ? task.tags[0] : UNTAGGED_KEY;
      const list = buckets.get(key);
      if (list) list.push(task);
      else buckets.set(key, [task]);
    }
    const order = tagOptions.map((tag) => tag.name);
    const rank = (key: string) => {
      const index = order.indexOf(key);
      return index >= 0 ? index : Number.MAX_SAFE_INTEGER;
    };
    return [...buckets.entries()]
      .sort((a, b) => {
        if (a[0] === UNTAGGED_KEY) return 1;
        if (b[0] === UNTAGGED_KEY) return -1;
        return rank(a[0]) - rank(b[0]) || a[0].localeCompare(b[0], "zh-CN");
      })
      .map(([key, items]) => ({
        key: `tag-${key}`,
        label: key === UNTAGGED_KEY ? "未分类" : key,
        tasks: items,
      }));
  }, [visibleTasks, groupBy, tagOptions]);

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
    if (
      !window.confirm(
        `确定删除任务「${task.title}」吗？任务记录会删除，产物目录会移入工作区回收站。`,
      )
    )
      return;
    void runAction(task, () => api.deleteTask(task.id), "任务已删除");
  };

  /** 把任务附件写进系统剪贴板：派发到桌面工具后，用户直接在 AI 客户端里 Ctrl+V */
  const copyAttachments = async (task: TaskItem) => {
    try {
      const count = await api.copyTaskAttachments(task.id);
      notify(`已复制 ${count} 个附件，直接在 CLI / AI 客户端里 Ctrl+V 粘贴即可`, "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleCompleteDesktop = async (task: TaskItem, summary: string) => {
    setBusyId(task.id);
    try {
      await api.completeDesktopTask(task.id, summary);
      notify("已标记桌面任务完成，等待审核", "success");
      setDesktopTarget(null);
      await loadTasks();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyId("");
    }
  };

  const loadMore = async () => {
    setLoadingMore(true);
    await loadTasks({ append: true, size: pageSize });
  };

  const handleReview = async (task: TaskItem, approved: boolean, note: string) => {
    setBusyId(task.id);
    try {
      await api.reviewTask(task.id, approved, note);
      notify(approved ? "任务审核通过" : "任务已打回待办", "success");
      setReviewTarget(null);
      setDetail(null);
      await loadTasks();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyId("");
    }
  };

  const renderTaskCard = (task: TaskItem) => {
    const meta = TASK_STATUS_META[task.status];
    const running = task.status === "running";
    const busy = busyId === task.id;
    const toolMode = bootstrap.tools.find(
      (tool) => tool.key === task.assignedTool,
    )?.mode;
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
            {task.reviewNote ? (
              <p className="mt-1 rounded-md bg-amber-50/70 px-2 py-1 text-[11px] leading-4 text-amber-700">
                审核备注：{task.reviewNote}
              </p>
            ) : null}
            <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-slate-400">
              <span>工具：{toolName(task.assignedTool)}</span>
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
                  onClick={() => setDetail({ task, tab: "attachments" })}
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
                  {progressStage(task, toolMode)}{" "}
                  · {task.progress}%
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
                    onClick={() => setDesktopTarget(task)}
                  >
                    <SquareCheck size={15} />
                  </IconAction>
                ) : null}
                <IconAction title="中止任务" onClick={() => handleAbort(task)} danger>
                  <Square size={15} />
                </IconAction>
              </>
            ) : (
              <IconAction title="派发 / 重新执行" onClick={() => handleDispatch(task)}>
                <Play size={15} />
              </IconAction>
            )}
            {task.status === "waiting_review" ? (
              <IconAction title="审核产物" onClick={() => setReviewTarget(task)}>
                <CheckCheck size={15} />
              </IconAction>
            ) : null}
            <IconAction
              title="编辑任务"
              disabled={running}
              onClick={() => setEditTask(task)}
            >
              <Pencil size={15} />
            </IconAction>
            {task.attachments.length > 0 ? (
              <IconAction
                title="复制附件到剪贴板（可直接粘进 CLI / AI 客户端）"
                onClick={() => void copyAttachments(task)}
              >
                <ClipboardCopy size={15} />
              </IconAction>
            ) : null}
            <IconAction
              title="查看产物"
              onClick={() => setDetail({ task, tab: "artifacts" })}
            >
              <Package size={15} />
            </IconAction>
            <IconAction
              title="执行历史"
              onClick={() => setDetail({ task, tab: "history" })}
            >
              <History size={15} />
            </IconAction>
            <IconAction
              title="查看实时日志"
              onClick={() => setDetail({ task, tab: "log" })}
            >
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

        <div className="mt-5 flex flex-wrap items-center gap-3">
          <div className="relative min-w-[240px] flex-1">
            <Search
              size={14}
              className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-slate-400"
            />
            <input
              value={keyword}
              onChange={(event) => setKeyword(event.target.value)}
              placeholder="搜索任务标题、描述或工具…"
              className={cn(inputClass, "pl-8")}
            />
          </div>
          <div className="flex items-center gap-1">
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
                    filter === item.key
                      ? "bg-white/20"
                      : // 有失败时把角标染红，避免用户漏掉待重跑的任务
                        item.key === "failed" && counts.failed > 0
                        ? "bg-rose-100 text-rose-600"
                        : "bg-slate-200/70 text-slate-500",
                  )}
                >
                  {counts[item.key]}
                </span>
              </button>
            ))}
          </div>
          <div className="flex items-center gap-1 rounded-lg bg-slate-100 p-0.5">
            <Tags size={13} className="ml-1.5 shrink-0 text-slate-400" />
            {GROUP_OPTIONS.map((item) => (
              <button
                key={item.key}
                type="button"
                onClick={() => setGroupBy(item.key)}
                className={cn(
                  "rounded-md px-2 py-1 text-[11px] transition",
                  groupBy === item.key
                    ? "bg-white font-medium text-slate-800 shadow-sm"
                    : "text-slate-500 hover:text-slate-700",
                )}
              >
                {item.label}
              </button>
            ))}
          </div>
        </div>
        {total > tasks.length ? (
          <p className="mt-2 text-[11px] text-slate-400">
            已加载 {tasks.length} / {total} 条，滚动到底部或点击「加载更多」查看更早的任务
          </p>
        ) : null}
      </header>

      <div className="flex-1 space-y-3 overflow-y-auto px-8 py-6">
        {loading ? (
          <div className="flex justify-center py-20 text-slate-400">
            <Loader2 className="animate-spin" />
          </div>
        ) : visibleTasks.length === 0 ? (
          <EmptyState
            icon={<ListTodo size={22} />}
            title={
              keyword.trim()
                ? "没有匹配的任务"
                : filter === "all"
                  ? "还没有任务"
                  : "该分类下暂无任务"
            }
            description={
              keyword.trim()
                ? "换个关键词试试，搜索范围包括标题、描述与工具名。"
                : "新建一个待办，关联知识库或会议文档，再派发给本地的 AI CLI 或桌面工具。"
            }
            action={
              <PrimaryButton onClick={() => setShowCreate(true)}>
                <Plus size={15} /> 新建待办
              </PrimaryButton>
            }
          />
        ) : (
          groupBy === "none" ? (
            visibleTasks.map(renderTaskCard)
          ) : (
            <div className="space-y-6">
              {groups.map((group) => (
                <section key={group.key}>
                  <header className="sticky top-0 z-10 -mx-1 mb-2 flex items-center gap-2 bg-slate-50/95 px-1 py-1 backdrop-blur">
                    {groupBy === "tag" ? (
                      <TagIcon size={12} className="text-slate-400" />
                    ) : groupBy === "workdir" ? (
                      <FolderTree size={12} className="text-slate-400" />
                    ) : (
                      <CalendarDays size={12} className="text-slate-400" />
                    )}
                    <h2
                      className="max-w-[60%] truncate text-xs font-semibold text-slate-700"
                      title={group.hint}
                    >
                      {group.label}
                    </h2>
                    <span className="rounded-full bg-slate-200/70 px-1.5 py-0.5 text-[10px] text-slate-600">
                      {group.tasks.length}
                    </span>
                    <span className="h-px flex-1 bg-slate-200" />
                  </header>
                  <div className="space-y-3">{group.tasks.map(renderTaskCard)}</div>
                </section>
              ))}
            </div>
          )
        )}
      </div>

      {total > tasks.length ? (
        <div className="border-t border-slate-200 bg-white/85 px-8 py-3 text-center backdrop-blur">
          <SecondaryButton onClick={() => void loadMore()} disabled={loadingMore}>
            {loadingMore ? <Loader2 size={14} className="animate-spin" /> : null}
            加载更多（剩余 {total - tasks.length} 条）
          </SecondaryButton>
        </div>
      ) : null}

      <TaskFormModal
        open={showCreate || editTask !== null}
        task={editTask}
        onClose={() => {
          setShowCreate(false);
          setEditTask(null);
        }}
        bootstrap={bootstrap}
        documents={documents}
        tags={tagOptions}
        onTagsChanged={() => void loadTags()}
        onDocumentsChanged={() => void reloadDocuments()}
        notify={notify}
        onSaved={() => void loadTasks()}
      />

      {detail ? (
        <TaskDetailDrawer
          task={detail.task}
          initialTab={detail.tab}
          onClose={() => setDetail(null)}
          onReview={(task) => setReviewTarget(task)}
          onCopyAttachments={(task) => void copyAttachments(task)}
          notify={notify}
        />
      ) : null}

      {reviewTarget ? (
        <ReviewModal
          task={reviewTarget}
          busy={busyId === reviewTarget.id}
          onClose={() => setReviewTarget(null)}
          onSubmit={(approved, note) =>
            void handleReview(reviewTarget, approved, note)
          }
        />
      ) : null}

      {desktopTarget ? (
        <DesktopCompleteModal
          task={desktopTarget}
          busy={busyId === desktopTarget.id}
          onClose={() => setDesktopTarget(null)}
          onSubmit={(summary) => void handleCompleteDesktop(desktopTarget, summary)}
        />
      ) : null}
    </div>
  );
}

function TaskFormModal({
  open,
  task,
  onClose,
  bootstrap,
  documents,
  tags,
  onTagsChanged,
  onDocumentsChanged,
  notify,
  onSaved,
}: {
  open: boolean;
  task: TaskItem | null;
  onClose: () => void;
  bootstrap: Bootstrap;
  documents: DocumentItem[];
  tags: TagInfo[];
  onTagsChanged: () => void;
  onDocumentsChanged: () => void;
  notify: (message: string, tone?: ToastTone) => void;
  onSaved: () => void;
}) {
  const defaultTool = bootstrap.tools.find((tool) => tool.mode === "cli")?.key ?? "";
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [workDir, setWorkDir] = useState("");
  const [workDirHistory, setWorkDirHistory] = useState<string[]>([]);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [selectedDocs, setSelectedDocs] = useState<string[]>([]);
  const [selectedTags, setSelectedTags] = useState<string[]>([]);
  const [newTag, setNewTag] = useState("");
  const [creatingTag, setCreatingTag] = useState(false);
  const [tool, setTool] = useState(defaultTool);
  const [autoRun, setAutoRun] = useState(false);
  const [docQuery, setDocQuery] = useState("");
  const [submitting, setSubmitting] = useState<"create" | "dispatch" | "">("");
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [pendingAttachments, setPendingAttachments] = useState<PendingAttachment[]>([]);
  const [dragActive, setDragActive] = useState(false);
  const [importingDocs, setImportingDocs] = useState(false);
  /** 新建流程中已落库的任务 ID：附件上传失败后重试时复用，避免重复建任务 */
  const createdTaskId = useRef<string | null>(null);

  useEffect(() => {
    if (!open) return;
    if (task) {
      setTitle(task.title);
      setDescription(task.description);
      setWorkDir(task.workDir ?? "");
      setSelectedDocs(task.contextDocIds);
      setSelectedTags(task.tags ?? []);
      setTool(task.assignedTool ?? "");
      setAutoRun(task.autoRun);
      setAttachments(task.attachments ?? []);
    } else {
      setTitle("");
      setDescription("");
      setWorkDir("");
      setSelectedDocs([]);
      setSelectedTags([]);
      setTool(defaultTool);
      setAutoRun(false);
      setAttachments([]);
    }
    setDocQuery("");
    setNewTag("");
    setSubmitting("");
    setPendingAttachments([]);
    setDragActive(false);
    setWorkDirHistory(readWorkDirHistory());
    setHistoryOpen(false);
    createdTaskId.current = null;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, task?.id, defaultTool]);

  // 历史下拉点外部自动收起，避免挡住下面的标签与文档区
  useEffect(() => {
    if (!historyOpen) return;
    const handle = (event: MouseEvent) => {
      const target = event.target as HTMLElement | null;
      if (!target?.closest("[data-workdir-history]")) setHistoryOpen(false);
    };
    document.addEventListener("mousedown", handle);
    return () => document.removeEventListener("mousedown", handle);
  }, [historyOpen]);

  const pickHistoryDir = (path: string) => {
    setWorkDir(path);
    setWorkDirHistory(rememberWorkDir(path));
    setHistoryOpen(false);
  };

  const forgetHistoryDir = (path: string) => {
    const next = readWorkDirHistory().filter((item) => item !== path);
    writeWorkDirHistory(next);
    setWorkDirHistory(next);
  };

  const toggleTag = (name: string) => {
    setSelectedTags((prev) => {
      if (prev.includes(name)) return prev.filter((item) => item !== name);
      if (prev.length >= TASK_TAG_MAX) return prev;
      return [...prev, name];
    });
  };

  const addTag = async () => {
    const name = newTag.trim().replace(/^#/, "").trim();
    if (!name) return;
    if (selectedTags.includes(name)) {
      setNewTag("");
      return;
    }
    if (selectedTags.length >= TASK_TAG_MAX) {
      notify(`单个任务最多挂 ${TASK_TAG_MAX} 个标签`, "error");
      return;
    }
    setCreatingTag(true);
    try {
      const created = await api.createTag(name);
      setSelectedTags((prev) =>
        prev.includes(created.name) ? prev : [...prev, created.name],
      );
      setNewTag("");
      onTagsChanged();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setCreatingTag(false);
    }
  };

  const removeTagEverywhere = async (name: string, taskCount: number) => {
    const message =
      taskCount > 0
        ? `删除标签「${name}」？它当前挂在 ${taskCount} 个任务上，删除后会一并从这些任务移除。`
        : `删除标签「${name}」？`;
    if (!window.confirm(message)) return;
    try {
      await api.deleteTag(name);
      setSelectedTags((prev) => prev.filter((item) => item !== name));
      onTagsChanged();
      notify("标签已删除", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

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

  const pickWorkDir = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择 AI 工作目录",
      });
      if (typeof picked === "string") {
        setWorkDir(picked);
        // 选过就记住，下次新建任务可以直接从历史下拉里选
        setWorkDirHistory(rememberWorkDir(picked));
      }
    } catch (error) {
      notify(`选择目录失败：${errText(error)}`, "error");
    }
  };

  /** 粘贴 / 拖拽进来的 File 先读成 data URL，落库时再交给后端解码 */
  const addBrowserFiles = async (files: File[]) => {
    if (files.length === 0) return;
    const accepted = files.filter((file) => {
      if (file.size > ATTACHMENT_MAX_BYTES) {
        notify(`「${file.name}」超过 50MB，未添加`, "error");
        return false;
      }
      return true;
    });
    if (accepted.length === 0) return;
    try {
      const items = await Promise.all(
        accepted.map(async (file, index) => {
          const dataUrl = await readFileAsDataUrl(file);
          const isImage = file.type.startsWith("image/");
          return {
            key: `${Date.now()}-${index}-${file.name}`,
            name: file.name || `粘贴的图片-${index + 1}.png`,
            size: file.size,
            dataBase64: dataUrl,
            preview: isImage ? dataUrl : undefined,
          } satisfies PendingAttachment;
        }),
      );
      setPendingAttachments((prev) => [...prev, ...items]);
      notify(`已添加 ${items.length} 个附件，保存任务后生效`, "success");
    } catch (error) {
      notify(`读取附件失败：${errText(error)}`, "error");
    }
  };

  /** 直接在描述框里 Ctrl+V：截图、复制的图片、复制的文件都会落到附件里 */
  const handleDescriptionPaste = (event: ReactClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(event.clipboardData?.files ?? []);
    if (files.length === 0) return;
    event.preventDefault();
    void addBrowserFiles(files);
  };

  const handleDescriptionDrop = (event: ReactDragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragActive(false);
    // Tauri 关闭了原生拖放拦截，这里拿到的是浏览器 File，可直接读内容
    const files = Array.from(event.dataTransfer?.files ?? []);
    if (files.length > 0) void addBrowserFiles(files);
  };

  const pickAttachments = async () => {
    try {
      const picked = await openDialog({
        multiple: true,
        title: "选择要附加的图片或文件",
        filters: [
          {
            name: "图片与文档",
            extensions: [
              "png",
              "jpg",
              "jpeg",
              "gif",
              "webp",
              "bmp",
              "svg",
              "pdf",
              "doc",
              "docx",
              "xls",
              "xlsx",
              "ppt",
              "pptx",
              "txt",
              "md",
              "csv",
              "json",
              "zip",
            ],
          },
        ],
      });
      if (!picked) return;
      const list = Array.isArray(picked) ? picked : [picked];
      setPendingAttachments((prev) => {
        const added: PendingAttachment[] = [];
        for (const path of list) {
          if (prev.some((item) => item.path === path)) continue;
          added.push({ key: `path-${path}`, name: baseName(path), size: 0, path });
        }
        return [...prev, ...added];
      });
    } catch (error) {
      notify(`选择附件失败：${errText(error)}`, "error");
    }
  };

  const removeSavedAttachment = async (attachment: Attachment) => {
    if (!task) return;
    if (!window.confirm(`删除附件「${attachment.name}」？`)) return;
    try {
      const updated = await api.deleteTaskAttachment(task.id, attachment.id);
      setAttachments(updated.attachments ?? []);
      notify("附件已删除", "success");
      onSaved();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  /** 关联知识库时可直接选一个本地目录，把里面的文档批量导入并自动勾选 */
  const importKnowledgeDir = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择要导入知识库的本地目录",
      });
      if (typeof picked !== "string") return;
      setImportingDocs(true);
      const result = await api.importDocuments("knowledge", [picked]);
      const ids = result.imported.map((doc) => doc.id);
      setSelectedDocs((prev) => [...new Set([...prev, ...ids])]);
      onDocumentsChanged();
      if (result.imported.length === 0) {
        const reason = result.skipped[0]?.reason ?? "目录里没有可导入的文档";
        notify(`没有导入任何文档：${reason}`, "error");
      } else {
        const skipped = result.skipped.length
          ? `，跳过 ${result.skipped.length} 个（${result.skipped[0].reason}）`
          : "";
        notify(`已导入 ${result.imported.length} 篇文档并自动勾选${skipped}`, "success");
      }
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setImportingDocs(false);
    }
  };

  /** 待上传附件统一在任务落库后提交：新建任务需要先拿到任务 ID */
  const uploadPending = async (taskId: string) => {
    if (pendingAttachments.length === 0) return;
    const files: AttachmentInput[] = pendingAttachments.map((item) =>
      item.path
        ? { name: item.name, path: item.path }
        : { name: item.name, dataBase64: item.dataBase64 },
    );
    await api.saveTaskAttachments(taskId, files);
    setPendingAttachments([]);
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
    // 手输的目录也纳入历史，方便下次快速选择
    if (workDir.trim()) setWorkDirHistory(rememberWorkDir(workDir));
    setSubmitting(dispatchNow ? "dispatch" : "create");
    try {
      const input: NewTaskInput = {
        title: title.trim(),
        description: description.trim(),
        contextDocIds: selectedDocs,
        assignedTool: tool || null,
        autoRun,
        tags: selectedTags,
        workDir: workDir.trim() || null,
      };
      // 新建时先落任务再传附件；如果附件上传失败，用户重试时不能再建一条重复任务，
      // 所以把已创建的任务 ID 记住，后续保存走更新。
      const editingId = task?.id;
      let finalId: string | null = editingId ?? createdTaskId.current ?? null;
      if (finalId) {
        await api.updateTask(finalId, input);
        // 附件是独立命令维护的，这里只补交新增的待上传项
        await uploadPending(finalId);
      } else {
        const created = await api.createTask(input);
        createdTaskId.current = created.id;
        finalId = created.id;
        // 附件必须在派发前落库，否则上下文文件里不会有它们
        await uploadPending(created.id);
      }
      if (dispatchNow && !editingId && finalId) {
        await api.dispatchTask(finalId, tool);
      }
      notify(
        editingId
          ? "任务已更新"
          : dispatchNow
            ? "任务已创建并派发"
            : "任务已创建",
        "success",
      );
      onSaved();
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
      title={task ? "编辑任务" : "新建待办"}
      description="任务描述与勾选的文档会写入上下文文件；选择本地工作目录后，AI 可按任务检索并修改该目录内容"
      width="max-w-3xl"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          {task ? (
            <PrimaryButton
              onClick={() => void submit(false)}
              disabled={submitting !== ""}
            >
              {submitting !== "" ? (
                <Loader2 size={13} className="animate-spin" />
              ) : null}
              保存修改
            </PrimaryButton>
          ) : (
            <>
              <SecondaryButton
                onClick={() => void submit(false)}
                disabled={submitting !== ""}
              >
                {submitting === "create" ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : null}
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
          )}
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
        <div>
          <div className="mb-1.5 flex items-center justify-between">
            <span className="text-xs font-medium text-slate-600">
              任务描述 <span className="font-normal text-slate-400">（可选）</span>
            </span>
            <span className="text-[11px] text-slate-400">
              支持拖拽 / 粘贴图片与附件
            </span>
          </div>
          <div
            className="relative"
            onDragOver={(event) => {
              event.preventDefault();
              setDragActive(true);
            }}
            onDragLeave={() => setDragActive(false)}
            onDrop={handleDescriptionDrop}
          >
            <textarea
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              onPaste={handleDescriptionPaste}
              placeholder="补充目标、约束、期望的产物形式…（可直接 Ctrl+V 粘贴截图）"
              className={cn(
                textareaClass,
                dragActive && "border-indigo-400 ring-2 ring-indigo-100",
              )}
              rows={3}
            />
            {dragActive ? (
              <div className="pointer-events-none absolute inset-0 flex items-center justify-center rounded-lg border-2 border-dashed border-indigo-300 bg-indigo-50/80 text-[11px] font-medium text-indigo-600">
                松手即可添加为附件
              </div>
            ) : null}
          </div>
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            {attachments.map((attachment) => (
              <AttachmentPill
                key={attachment.id}
                name={attachment.name}
                kind={attachment.kind}
                size={attachment.size}
                onRemove={() => void removeSavedAttachment(attachment)}
              />
            ))}
            {pendingAttachments.map((item) => (
              <AttachmentPill
                key={item.key}
                name={item.name}
                size={item.size}
                preview={item.preview}
                onRemove={() =>
                  setPendingAttachments((prev) => prev.filter((p) => p.key !== item.key))
                }
              />
            ))}
            <SecondaryButton onClick={() => void pickAttachments()} className="px-2 py-1">
              <Paperclip size={12} /> 添加附件
            </SecondaryButton>
            {pendingAttachments.length > 0 ? (
              <span className="text-[10.5px] text-amber-600">
                {pendingAttachments.length} 个附件待保存（点「保存修改」后生效）
              </span>
            ) : null}
          </div>
          <p className="mt-1 text-[11px] leading-4 text-slate-400">
            图片与附件会复制到工作区，派发时随上下文一起交给 AI；执行后可在任务卡片点「复制附件」，
            直接粘贴进 CLI 或 AI 客户端。
          </p>
        </div>

        <Field label="AI 工作目录" hint="可选，选中后 AI 可读写">
          <div className="flex items-center gap-2">
            <input
              value={workDir}
              onChange={(event) => setWorkDir(event.target.value)}
              placeholder="选择代码项目或资料目录，AI 会按任务检索并修改其中内容"
              className={inputClass}
            />
            <SecondaryButton onClick={() => void pickWorkDir()} className="shrink-0">
              <FolderSearch size={13} /> 选择目录
            </SecondaryButton>
            {workDirHistory.length > 0 ? (
              <div
                className="relative shrink-0"
                title="从最近使用的目录中快速选择"
                data-workdir-history
              >
                <SecondaryButton
                  onClick={() => setHistoryOpen((prev) => !prev)}
                  className="whitespace-nowrap"
                >
                  <History size={13} /> 历史
                </SecondaryButton>
                {historyOpen ? (
                  <div className="absolute right-0 top-full z-20 mt-1 w-80 overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xl">
                    <div className="flex items-center justify-between border-b border-slate-100 px-3 py-2 text-[11px] text-slate-400">
                      <span>最近使用的目录</span>
                      <span>点击填入</span>
                    </div>
                    <ul className="max-h-60 overflow-y-auto py-1">
                      {workDirHistory.map((path) => (
                        <li key={path} className="group flex items-center gap-1 px-1">
                          <button
                            type="button"
                            onClick={() => pickHistoryDir(path)}
                            title={path}
                            className="flex min-w-0 flex-1 items-start gap-2 rounded-lg px-2 py-2 text-left transition hover:bg-slate-50"
                          >
                            <FolderOpen size={13} className="mt-0.5 shrink-0 text-slate-400" />
                            <span className="min-w-0 flex-1">
                              <span className="block truncate text-xs font-medium text-slate-700">
                                {workDirLabel(path)}
                              </span>
                              <span className="block truncate text-[10.5px] text-slate-400">
                                {path}
                              </span>
                            </span>
                          </button>
                          <button
                            type="button"
                            onClick={() => forgetHistoryDir(path)}
                            title="从历史中移除"
                            className="shrink-0 rounded p-1 text-slate-300 opacity-0 transition hover:text-rose-500 group-hover:opacity-100"
                          >
                            <X size={12} />
                          </button>
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : null}
              </div>
            ) : null}
            {workDir ? (
              <IconAction title="清除工作目录" onClick={() => setWorkDir("")}>
                <X size={14} />
              </IconAction>
            ) : null}
          </div>
          <p className="mt-1 text-[11px] leading-4 text-amber-600/90">
            选中后 AI 会以该目录为工作目录，可按任务修改项目文件（仅改动相关内容）；交付产物仍写入任务产物目录。
          </p>
        </Field>

        <div>
          <div className="mb-1.5 flex items-center justify-between">
            <span className="text-xs font-medium text-slate-600">任务标签</span>
            <span className="text-[11px] text-slate-400">
              已选 {selectedTags.length} / {TASK_TAG_MAX}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {tags.map((tag) => {
              const active = selectedTags.includes(tag.name);
              const full = !active && selectedTags.length >= TASK_TAG_MAX;
              return (
                <span key={tag.name} className="group relative">
                  <button
                    type="button"
                    onClick={() => toggleTag(tag.name)}
                    disabled={full}
                    title={active ? "取消选择" : "选中该标签"}
                    className={cn(
                      "rounded-md px-2 py-1 text-[11px] ring-1 ring-inset transition",
                      active
                        ? cn(tagColorClass(tag.name), "font-medium")
                        : "bg-white text-slate-500 ring-slate-200 hover:bg-slate-50",
                      full && "cursor-not-allowed opacity-40",
                    )}
                  >
                    {tag.name}
                    <span className="ml-1 text-[9px] opacity-60">{tag.taskCount}</span>
                  </button>
                  <button
                    type="button"
                    title="从所有任务中删除该标签"
                    onClick={() => void removeTagEverywhere(tag.name, tag.taskCount)}
                    className="absolute -right-1 -top-1 hidden h-3.5 w-3.5 items-center justify-center rounded-full bg-white text-slate-400 ring-1 ring-slate-200 transition hover:text-rose-500 group-hover:flex"
                  >
                    <X size={9} />
                  </button>
                </span>
              );
            })}
            <span className="relative">
              <input
                value={newTag}
                onChange={(event) => setNewTag(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void addTag();
                  }
                }}
                maxLength={TAG_NAME_MAX}
                placeholder="+ 新标签"
                className="w-28 rounded-md border border-dashed border-slate-300 px-2 py-1 text-[11px] text-slate-700 outline-none transition focus:border-indigo-400"
              />
              {creatingTag ? (
                <Loader2
                  size={11}
                  className="absolute right-1.5 top-1/2 -translate-y-1/2 animate-spin text-indigo-500"
                />
              ) : null}
            </span>
            {tags.length === 0 ? (
              <span className="text-[10.5px] text-slate-400">
                输入名称后回车即可新建分类标签
              </span>
            ) : null}
          </div>
        </div>

        <div>
          <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2">
            <span className="text-xs font-medium text-slate-600">
              关联知识库 / 会议文档
            </span>
            <span className="flex items-center gap-2 text-[11px] text-slate-400">
              已选 {selectedDocs.length} 篇
              <SecondaryButton
                onClick={() => void importKnowledgeDir()}
                disabled={importingDocs}
                className="px-2 py-1"
                title="选择本地目录，批量导入其中的 md / txt / Word / Excel 文档"
              >
                {importingDocs ? (
                  <Loader2 size={12} className="animate-spin" />
                ) : (
                  <FolderSearch size={12} />
                )}
                从本地目录导入
              </SecondaryButton>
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
                没有可用的知识或会议文档，可点右上角「从本地目录导入」批量导入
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

const DETAIL_TABS = [
  { key: "artifacts", label: "产物", icon: Package },
  { key: "attachments", label: "附件", icon: Paperclip },
  { key: "history", label: "执行历史", icon: History },
  { key: "log", label: "运行日志", icon: Terminal },
] as const;

function formatSize(size: number): string {
  if (size >= 1024 * 1024) return `${(size / 1024 / 1024).toFixed(1)} MB`;
  if (size >= 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${size} B`;
}

function runDuration(run: TaskRun): string {
  if (!run.startedAt || !run.finishedAt) return "—";
  const start = new Date(run.startedAt.replace(" ", "T")).getTime();
  const end = new Date(run.finishedAt.replace(" ", "T")).getTime();
  if (Number.isNaN(start) || Number.isNaN(end)) return "—";
  const seconds = Math.max(0, Math.round((end - start) / 1000));
  return seconds >= 60
    ? `${Math.floor(seconds / 60)}m ${seconds % 60}s`
    : `${seconds}s`;
}

function TaskDetailDrawer({
  task,
  initialTab,
  onClose,
  onReview,
  onCopyAttachments,
  notify,
}: {
  task: TaskItem;
  initialTab: "artifacts" | "attachments" | "history" | "log";
  onClose: () => void;
  onReview: (task: TaskItem) => void;
  onCopyAttachments: (task: TaskItem) => void;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [tab, setTab] = useState<"artifacts" | "attachments" | "history" | "log">(initialTab);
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

  useEffect(() => {
    if (tab !== "log") return;
    let active = true;
    setLoadingLog(true);
    api
      .getTaskLog(task.id)
      .then((content) => {
        if (active) setLogText(content);
      })
      .catch((error) => notify(errText(error), "error"))
      .finally(() => {
        if (active) setLoadingLog(false);
      });
    const unlisten = listen<TaskLogEvent>("task-log", (event) => {
      if (event.payload.taskId === task.id) {
        setLogText((prev) => `${prev}${event.payload.line}\n`);
      }
    });
    return () => {
      active = false;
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

function ReviewModal({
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
          <SecondaryButton
            onClick={() => onSubmit(false, note)}
            disabled={busy}
          >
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
function DesktopCompleteModal({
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
