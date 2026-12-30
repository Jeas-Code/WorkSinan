import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  CalendarDays,
  ClipboardCheck,
  Download,
  FolderTree,
  GitBranch,
  ListTodo,
  Loader2,
  Plus,
  RefreshCw,
  Search,
  Tag as TagIcon,
  Tags,
  Upload,
} from "lucide-react";
import { api } from "../lib/api";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  Bootstrap,
  DigitalEmployee,
  DocumentItem,
  SopDistillDraft,
  TagInfo,
  TaskItem,
  TaskStatusCounts,
  ToastTone,
} from "../lib/types";
import { cn, errText } from "../lib/utils";
import {
  Modal,
  EmptyState,
  inputClass,
  PrimaryButton,
  SecondaryButton,
} from "../components/ui";
import { useConfirm } from "../lib/confirm";
import {
  FILTERS,
  GROUP_OPTIONS,
  groupTasks,
  mergeWorkDirHistory,
} from "./tasks/helpers";
import type { DetailTabKey, FilterKey, GroupKey } from "./tasks/helpers";
import {
  buildPipelineBatches,
  countDownstreamDependents,
  summarizeDependencies,
} from "./tasks/autonomyHelpers";
import type { PipelineBatch } from "./tasks/autonomyHelpers";
import { PipelineBatchCard } from "./tasks/PipelineBatchCard";
import { TaskViews } from "./tasks/TaskViews";
import { TaskCard } from "./tasks/TaskCard";
import { TaskFormModal } from "./tasks/TaskFormModal";
import { TaskDetailDrawer } from "./tasks/TaskDetailDrawer";
import { DesktopCompleteModal, ReviewModal } from "./tasks/TaskModals";
import {
  ClarificationModal,
  DailyDigestBanner,
  PlaybookModal,
} from "./tasks/AutonomyModals";
import { AdvisorModal } from "./tasks/AdvisorModal";
import { ReviewInboxModal } from "./tasks/ReviewInboxModal";
import { TaskExportModal, TaskImportModal } from "./tasks/TaskTransferModals";

interface Props {
  bootstrap: Bootstrap;
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
  initialTaskId?: string | null;
  initialCreate?: boolean;
  initialReview?: boolean;
  onConsumeCreate?: () => void;
  onConsumeReview?: () => void;
  onConsumeInitialTaskId?: () => void;
  onOpenGoals?: () => void;
  onOpenGroup?: (groupId: string) => void;
}

// 仅保留当前运行期间的浏览位置，避免将任务检索词写入工作区或浏览器存储。
const taskPositions = new Map<string, {
  filter: FilterKey;
  keyword: string;
  top: number;
  loaded: number;
}>();

export default function TasksView({
  bootstrap,
  notify,
  initialTaskId,
  initialCreate,initialReview,onConsumeCreate,onConsumeReview,
  onConsumeInitialTaskId,
  onOpenGoals,
  onOpenGroup,
}: Props) {
  const confirm = useConfirm();
  const [tasks, setTasks] = useState<TaskItem[]>([]);
  const [documents, setDocuments] = useState<DocumentItem[]>([]);
  const [position] = useState(() => taskPositions.get(bootstrap.workspaceRoot));
  const [filter, setFilter] = useState<FilterKey>(position?.filter ?? "all");
  const [keyword, setKeyword] = useState(position?.keyword ?? "");
  const listRef = useRef<HTMLDivElement>(null);
  const restorePosition = useRef(position);
  const taskRows = useRef(tasks);
  taskRows.current = tasks;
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
  const [showViews,setShowViews]=useState(false);
  const [showPlaybook, setShowPlaybook] = useState(false);
  const [distillDraft, setDistillDraft] = useState<SopDistillDraft | null>(null);
  const [distillingKey, setDistillingKey] = useState<string | null>(null);
  const [showAdvisor, setShowAdvisor] = useState(false);
  const [showReviewInbox, setShowReviewInbox] = useState(false);
  const [waiver,setWaiver]=useState<{task:TaskItem;items:TaskItem[]}|null>(null);
  const [reason,setReason]=useState("");
  const [related,setRelated]=useState<TaskItem[]>([]);
  useEffect(()=>{
    if(initialCreate){setShowCreate(true);onConsumeCreate?.();}
    if(initialReview){setShowReviewInbox(true);onConsumeReview?.();}
  },[initialCreate,initialReview,onConsumeCreate,onConsumeReview]);
  const [openConflictCount, setOpenConflictCount] = useState(0);
  const [showImport, setShowImport] = useState(false);
  const [showExport, setShowExport] = useState(false);
  const [editTask, setEditTask] = useState<TaskItem | null>(null);
  const [detail, setDetail] = useState<{
    taskId: string;
    fallbackTask: TaskItem;
    tab: DetailTabKey;
    origin?: { x: number; y: number };
  } | null>(null);
  const [reviewTarget, setReviewTarget] = useState<TaskItem | null>(null);
  const [clarifyTarget, setClarifyTarget] = useState<TaskItem | null>(null);
  const [desktopTarget, setDesktopTarget] = useState<TaskItem | null>(null);
  const [digestTick, setDigestTick] = useState(0);
  const [busyId, setBusyId] = useState("");
  const [loading, setLoading] = useState(true);
  const [tagOptions, setTagOptions] = useState<TagInfo[]>([]);
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [groupBy, setGroupBy] = useState<GroupKey>(() => {
    const saved = window.localStorage.getItem("worksinan.taskGroup");
    return saved === "pipeline" || saved === "tag" || saved === "workdir" || saved === "none"
      ? saved
      : "date";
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
  const lastQuery = useRef(position ? JSON.stringify([position.filter, position.keyword]) : "");
  useLayoutEffect(() => {
    const container = listRef.current;
    return () => {
      if (!container || restorePosition.current) return;
      taskPositions.set(bootstrap.workspaceRoot, {
        filter: queryRef.current.filter,
        keyword: queryRef.current.keyword,
        top: container.scrollTop,
        loaded: loadedRef.current,
      });
    };
  }, [bootstrap.workspaceRoot]);
  useLayoutEffect(() => {
    if (loading || !restorePosition.current || !listRef.current) return;
    const saved = restorePosition.current;
    if (saved.filter === filter && saved.keyword === keyword) listRef.current.scrollTop = saved.top;
    restorePosition.current = undefined;
  }, [loading, filter, keyword]);
  const activeDetailId=detail?.taskId;

  const loadTasks = useCallback(
    async (options: { append?: boolean; size?: number } = {}) => {
      const { filter: currentFilter, keyword: currentKeyword } = queryRef.current;
      const key=JSON.stringify([currentFilter,currentKeyword]);
      const sameQuery = key === lastQuery.current;
      const append = options.append && sameQuery;
      const limit = options.size ?? (sameQuery ? Math.max(loadedRef.current, restorePosition.current?.loaded ?? 0, pageSize) : pageSize);
      const offset = append ? loadedRef.current : 0;
      const seq = ++requestSeq.current;
      try {
        const fetchPage=(start:number,size:number)=>api.listTasks({
          keyword:currentKeyword.trim()||undefined,
          status:currentFilter==="all"?undefined:currentFilter,
          limit:Math.min(500,size),offset:start,
        });
        const page=await fetchPage(offset,limit);
        while(!append && page.items.length<Math.min(page.total,limit)){
          if(seq!==requestSeq.current)return;
          const next=await fetchPage(page.items.length,limit-page.items.length);
          if(!next.items.length)break;
          page.items.push(...next.items);
        }
        if (seq !== requestSeq.current || currentFilter !== queryRef.current.filter || currentKeyword !== queryRef.current.keyword) return;
        if (!sameQuery && listRef.current) listRef.current.scrollTop = 0;
        lastQuery.current = key;
        setTotal(page.total);
        setCounts(page.statusCounts);
        mergeWorkDirHistory(
          page.workDirs
            .map((item) => item.path)
            .filter((path): path is string => Boolean(path)),
        );
        setTasks((prev) => {
          if (!append) return page.items;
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

  // 高频进度/产物事件合并刷新：多任务并行跑时避免连续触发全量列表 IPC 查询
  useTauriEvent("tasks-changed", () => {
    void loadTasks();
    setDigestTick((n) => n + 1);
  });
  useTauriEvent<{taskId:string;status:string;progress:number}>("task-updated", (event) => {
    const item = taskRows.current.find(row => row.id === event.taskId);
    if (event.status === "running" && item?.status === "running") {
      if (item.progress !== event.progress) {
        setTasks(rows => rows.map(row => row.id === event.taskId && row.status === "running"
          ? { ...row, progress: event.progress } : row));
      }
      return;
    }
    void loadTasks();
    setDigestTick(n => n + 1);
  });
  useTauriEvent("task-output", () => {
    setDigestTick(n => n + 1);
  }, { debounceMs: 150 });
  const loadEmployees = useCallback(async () => {
    try {
      setEmployees(await api.listEmployees(false));
    } catch {
      setEmployees([]);
    }
  }, []);

  useEffect(() => {
    void loadEmployees();
  }, [loadEmployees]);

  const loadInboxSummary = useCallback(async () => {
    try {
      const summary = await api.getReviewInboxSummary();
      setOpenConflictCount(summary.openConflictCount);
    } catch {
      // 摘要加载失败不阻断任务列表
    }
  }, []);

  useEffect(() => {
    void loadInboxSummary();
  }, [loadInboxSummary]);

  useTauriEvent("tags-changed", () => void loadTags());
  useTauriEvent("employees-changed", () => void loadEmployees());
  useTauriEvent("facts-changed", () => void loadInboxSummary());
  useTauriEvent("insights-changed", () => setDigestTick((n) => n + 1));

  const employeeMap = useMemo(() => {
    const map = new Map<string, DigitalEmployee>();
    for (const emp of employees) map.set(emp.id, emp);
    return map;
  }, [employees]);

  useEffect(()=>{
    let active=true;
    const loaded = new Set(tasks.map(t=>t.id));
    const ids=new Set(tasks.flatMap(t=>t.dependsOn??[]).filter(id=>!loaded.has(id)));
    if(activeDetailId && !loaded.has(activeDetailId)) ids.add(activeDetailId);
    if (!ids.size){setRelated([]);return;}
    void api.tasksById([...ids]).then(rows=>{if(active)setRelated(rows)}).catch(err=>{if(active)notify(errText(err),"error")});
    return ()=>{active=false};
  },[tasks,activeDetailId,notify]);
  const taskMap = useMemo(() => {
    const map = new Map<string, TaskItem>(related.map(t=>[t.id,t]));
    for (const item of tasks) map.set(item.id, item);
    return map;
  }, [tasks,related]);

  // 始终从最新 tasks 列表解析抽屉内展示的任务，避免后台状态变更后抽屉停留在旧快照
  const activeDetailTask = useMemo(
    () => (detail ? (taskMap.get(detail.taskId) ?? detail.fallbackTask) : null),
    [detail, taskMap],
  );

  // 从群聊点击关联任务跳转而来时，自动定位并打开该任务的详情抽屉
  useEffect(() => {
    if (!initialTaskId) return;
    let active=true;
    void api.tasksById([initialTaskId]).then(([hit])=>{
      if(!active)return;
      if(!hit){notify("任务不存在或已移除","error");return;}
      if(hit.status==="waiting_review" && hit.clarificationQuestion){
        setClarifyTarget(hit);
        return;
      }
      setDetail({taskId:hit.id,fallbackTask:hit,tab:hit.status==="running"?"log":"artifacts"});
    }).catch(error=>{if(active)notify(errText(error),"error")})
      .finally(()=>{if(active)onConsumeInitialTaskId?.()});
    return ()=>{active=false};
  }, [initialTaskId,notify,onConsumeInitialTaskId]);

  const downstreamMap = useMemo(() => countDownstreamDependents(tasks), [tasks]);

  const pipelineView = useMemo(
    () => (groupBy === "pipeline" ? buildPipelineBatches(tasks) : null),
    [tasks, groupBy],
  );

  const groups = useMemo(
    () => (groupBy === "pipeline" ? [] : groupTasks(tasks, groupBy, tagOptions)),
    [tasks, groupBy, tagOptions],
  );

  const toolMap = useMemo(() => {
    const map = new Map<string, { name: string; mode: string }>();
    for (const tool of bootstrap.tools) {
      map.set(tool.key, { name: tool.name, mode: tool.mode });
    }
    return map;
  }, [bootstrap.tools]);

  const runAction = useCallback(
    async (task: TaskItem, action: () => Promise<void>, successMessage?: string) => {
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
    },
    [loadTasks, notify],
  );

  const handleDispatch = useCallback(
    (task: TaskItem) => {
      if (!task.assignedTool) {
        notify("该任务还没有分配 AI 工具，请先创建时选择或重新创建任务", "error");
        return;
      }
      const unresolved=(task.dependsOn??[]).filter(id=>taskMap.get(id)?.status!=="done");
      if(unresolved.length){
        if(unresolved.some(id=>!task.weakDependsOn?.includes(id)||!taskMap.has(id))){
          notify("请先完成强依赖或修复缺失的前置任务","error");return;
        }
        setReason("");setWaiver({task,items:unresolved.map(id=>taskMap.get(id)!)});return;
      }
      void runAction(
        task,
        () => api.dispatchTask(task.id, task.assignedTool),
        "任务已派发，正在后台执行",
      );
    },
    [notify, runAction,taskMap],
  );

  const handleRerun = useCallback(
    (task: TaskItem) => {
      const employee = task.employeeId ? employeeMap.get(task.employeeId) : undefined;
      if (!task.assignedTool && employee?.runtimeMode !== "cloud_llm") {
        notify("该任务还没有分配 AI 工具，请先编辑任务选择 AI 工具", "error");
        return;
      }
      const unresolved = (task.dependsOn ?? []).filter(
        (id) => taskMap.get(id)?.status !== "done",
      );
      if (unresolved.length > 0) {
        notify("请先完成前置依赖任务后再重跑", "error");
        return;
      }
      void confirm({
        title: "确认从头重跑",
        message: `「${task.title}」将沿用原任务和产物目录，可能覆盖文件或重复执行外部操作。请先核对上轮产物和回执。确定重新执行吗？`,
        confirmLabel: "确认重跑",
        danger: true,
      }).then((ok) => {
        if (ok) void runAction(
          task,
          () => api.rerunTask(task.id, task.assignedTool),
          "任务已重新派发，正在后台执行",
        );
      });
    },
    [confirm, employeeMap, notify, runAction, taskMap],
  );

  const handleAbort = useCallback(
    (task: TaskItem) => {
      void confirm({
        title: "中止任务",
        message: `确定中止「${task.title}」吗？`,
        danger: true,
      }).then((ok) => {
        if (ok) void runAction(task, () => api.abortTask(task.id), "已发送中止指令");
      });
    },
    [confirm, runAction],
  );

  const handleDelete = useCallback(
    (task: TaskItem) => {
      void confirm({
        title: "删除任务",
        message: `确定删除任务「${task.title}」吗？任务记录会删除，产物目录会移入工作区回收站。`,
        danger: true,
      }).then((ok) => {
        if (ok) void runAction(task, () => api.deleteTask(task.id), "任务已删除");
      });
    },
    [confirm, runAction],
  );

  /** 把任务附件写进系统剪贴板：派发到桌面工具后，用户直接在 AI 客户端里 Ctrl+V */
  const copyAttachments = useCallback(
    async (task: TaskItem) => {
      try {
        const count = await api.copyTaskAttachments(task.id);
        notify(`已复制 ${count} 个附件，直接在 CLI / AI 客户端里 Ctrl+V 粘贴即可`, "success");
      } catch (error) {
        notify(errText(error), "error");
      }
    },
    [notify],
  );

  const handleOpenDetail = useCallback(
    (task: TaskItem, tab: DetailTabKey, origin?: { x: number; y: number }) => {
      setDetail({ taskId: task.id, fallbackTask: task, tab, origin });
    },
    [],
  );

  const handleOpenOutputDir = useCallback(
    (outputDir: string) => {
      api.openOutputDir(outputDir).catch((error) => notify(errText(error), "error"));
    },
    [notify],
  );

  const handleDistillTask = useCallback(
    async (task: TaskItem) => {
      if (distillingKey) return;
      setDistillingKey(`task:${task.id}`);
      try {
        const draft = await api.distillSopDraft({
          source: { kind: "task", task_id: task.id },
          includeAntiPatterns: true,
          includeVerifyCmd: true,
        });
        setDistillDraft(draft);
        setDetail(null);
        setShowPlaybook(true);
      } catch (error) {
        notify(`提炼 SOP 失败：${errText(error)}`, "error");
      } finally {
        setDistillingKey(null);
      }
    },
    [distillingKey, notify],
  );

  const handleDistillBatch = useCallback(
    async (batch: PipelineBatch) => {
      if (distillingKey) return;
      setDistillingKey(`batch:${batch.key}`);
      try {
        const draft = await api.distillSopDraft({
          source: {
            kind: "pipeline_batch",
            task_ids: batch.tasks.map((t) => t.id),
            root_task_id: batch.tasks[0]?.id ?? null,
          },
          hintName: `${batch.title} SOP`,
          includeAntiPatterns: true,
          includeVerifyCmd: true,
        });
        setDistillDraft(draft);
        setShowPlaybook(true);
      } catch (error) {
        notify(`提炼流水线 SOP 失败：${errText(error)}`, "error");
      } finally {
        setDistillingKey(null);
      }
    },
    [distillingKey, notify],
  );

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

  const handleReview = async (
    task: TaskItem,
    approved: boolean,
    note: string,
    archiveToKnowledge = false,
  ) => {
    setBusyId(task.id);
    try {
      const warning=await api.reviewTask(task.id, approved, note, archiveToKnowledge,task.revision);
      if(warning)notify((approved?"已通过。":"已打回。")+warning,"error");
      else notify(
        approved
          ? archiveToKnowledge
            ? "任务审核通过并已沉淀至知识库"
            : "任务审核通过"
          : "任务已打回待办",
        "success",
      );
      setReviewTarget(null);
      setDetail(null);
      await loadTasks();
      setDigestTick((n) => n + 1);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyId("");
    }
  };

  const handleAnswerClarification = async (
    task: TaskItem,
    answer: string,
    dispatchNow: boolean,
  ) => {
    setBusyId(task.id);
    try {
      const failure=await api.answerClarification(task.id, answer, dispatchNow,task.revision);
      if(failure)notify("回复已保存，派发未完成："+failure,"error");
      else notify(
        dispatchNow ? "已回复澄清并重新派发任务" : "已保存回复，任务已回到待办",
        "success",
      );
      setClarifyTarget(null);
      await loadTasks();
      setDigestTick((n) => n + 1);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyId("");
    }
  };

  const renderTaskCard = (task: TaskItem) => {
    const info = task.assignedTool ? toolMap.get(task.assignedTool) : undefined;
    const employee = task.employeeId ? employeeMap.get(task.employeeId) : undefined;
    return (
      <TaskCard
        key={task.id}
        task={task}
        toolName={info?.name ?? task.assignedTool ?? "未分配"}
        toolMode={info?.mode}
        employee={employee}
        depSummary={summarizeDependencies(task, taskMap)}
        downstreamCount={downstreamMap.get(task.id) ?? 0}
        busy={busyId === task.id}
        onDispatch={handleDispatch}
        onRerun={handleRerun}
        onAbort={handleAbort}
        onDelete={handleDelete}
        onEdit={setEditTask}
        onReview={setReviewTarget}
        onClarify={setClarifyTarget}
        onCompleteDesktop={setDesktopTarget}
        onCopyAttachments={(item) => void copyAttachments(item)}
        onOpenDetail={handleOpenDetail}
        onOpenOutputDir={handleOpenOutputDir}
      />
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
          <div className="flex flex-wrap items-center justify-end gap-2">
            <SecondaryButton onClick={()=>setShowViews(true)}>多视图与批量操作</SecondaryButton>
            <SecondaryButton onClick={() => void loadTasks()}>
              <RefreshCw size={14} /> 刷新
            </SecondaryButton>
            <SecondaryButton onClick={() => setShowImport(true)}>
              <Upload size={14} /> 导入
            </SecondaryButton>
            <SecondaryButton onClick={() => setShowExport(true)}>
              <Download size={14} /> 导出
            </SecondaryButton>
            <SecondaryButton onClick={() => setShowReviewInbox(true)}>
              <ClipboardCheck size={14} /> 审核收件箱
              {openConflictCount + counts.waiting_review > 0 ? (
                <span
                  className={cn(
                    "ml-0.5 rounded-full px-1.5 py-0.5 text-[10px] font-semibold",
                    openConflictCount > 0
                      ? "bg-rose-100 text-rose-700"
                      : "bg-amber-100 text-amber-800",
                  )}
                >
                  {openConflictCount + counts.waiting_review}
                </span>
              ) : null}
            </SecondaryButton>
            <SecondaryButton onClick={() => setShowPlaybook(true)}>
              <GitBranch size={14} /> 流水线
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
            已加载 {tasks.length} / {total} 条，点击「加载更多」查看更早的任务
          </p>
        ) : null}
      </header>

      <div ref={listRef} className="flex-1 space-y-3 overflow-y-auto px-8 py-6">
        <DailyDigestBanner
          refreshSignal={digestTick}
          onOpenReviewFilter={() => setFilter("waiting_review")}
          onOpenAdvisor={() => setShowAdvisor(true)}
          onOpenGoals={onOpenGoals}
          onOpenGroup={onOpenGroup}
          onTasksMutated={() => void loadTasks()}
          notify={notify}
          onSelectClarification={(taskId) => {
            void api.tasksById([taskId]).then(([hit])=>{
              if(hit?.clarificationQuestion)setClarifyTarget(hit);
              else notify("该问题已处理或已移除","info");
            }).catch(e=>notify(errText(e),"error"));
          }}
        />
        {loading ? (
          <div className="flex justify-center py-20 text-slate-400">
            <Loader2 className="animate-spin" />
          </div>
        ) : tasks.length === 0 ? (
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
        ) : groupBy === "none" ? (
          tasks.map(renderTaskCard)
        ) : groupBy === "pipeline" && pipelineView ? (
          <div className="space-y-5">
            {pipelineView.batches.length > 0 ? (
              <div className="space-y-4">
                {pipelineView.batches.map((batch) => (
                  <PipelineBatchCard
                    key={batch.key}
                    batch={batch}
                    renderTask={(item) => renderTaskCard(item)}
                    onDistillBatch={(b) => void handleDistillBatch(b)}
                    distilling={distillingKey === `batch:${batch.key}`}
                  />
                ))}
              </div>
            ) : (
              <div className="rounded-xl border border-dashed border-slate-200 bg-white/70 px-4 py-3 text-xs text-slate-500">
                当前列表中暂无多阶段串联任务；通过「流水线」拉起或为任务设置「前置依赖」后，会自动按批次聚合并展示进度条。
              </div>
            )}
            {pipelineView.standalone.length > 0 ? (
              <section>
                <header className="sticky top-0 z-10 -mx-1 mb-2 flex items-center gap-2 bg-slate-50/95 px-1 py-1 backdrop-blur">
                  <ListTodo size={12} className="text-slate-400" />
                  <h2 className="text-xs font-semibold text-slate-700">独立任务</h2>
                  <span className="rounded-full bg-slate-200/70 px-1.5 py-0.5 text-[10px] text-slate-600">
                    {pipelineView.standalone.length}
                  </span>
                  <span className="h-px flex-1 bg-slate-200" />
                </header>
                <div className="space-y-3">
                  {pipelineView.standalone.map(renderTaskCard)}
                </div>
              </section>
            ) : null}
          </div>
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

      {waiver && <Modal open title="提前执行 · 仅本次有效" onClose={()=>setWaiver(null)}
        footer={<><SecondaryButton onClick={()=>setWaiver(null)}>继续等待</SecondaryButton>
        <PrimaryButton disabled={!reason.trim()} onClick={()=>{
          setWaiver(null);
          void runAction(waiver.task,()=>api.waiveAndRun(waiver.task,reason.trim(),waiver.items.map(t=>[t.id,t.revision??0])),"已记录放行原因并派发");
        }}>确认放行</PrimaryButton></>}>
        <p className="mb-3 text-sm">以下弱依赖尚未完成，其结果不会提供给本次执行。</p>
        {waiver.items.map(t=><p key={t.id} className="mb-2 text-sm font-medium">{t.title}</p>)}
        <input className={inputClass} placeholder="填写本次放行原因" aria-label="放行原因" value={reason} onChange={e=>setReason(e.target.value)}/>
      </Modal>}
      <TaskViews open={showViews} onClose={()=>setShowViews(false)}
        onOpen={task=>{setShowViews(false);handleOpenDetail(task,task.status==="running"?"log":"artifacts")}}
        onReview={task=>{setShowViews(false);if(task.clarificationQuestion)setClarifyTarget(task);else setReviewTarget(task)}}
        notify={notify} onChanged={()=>void loadTasks()}/>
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

      {detail && activeDetailTask ? (
        <TaskDetailDrawer
          task={activeDetailTask}
          initialTab={detail.tab}
          origin={detail.origin}
          onClose={() => setDetail(null)}
          onReview={(task) => task.clarificationQuestion ? setClarifyTarget(task) : setReviewTarget(task)}
          onRerun={handleRerun}
          onCopyAttachments={(task) => void copyAttachments(task)}
          onDistillSop={(task) => void handleDistillTask(task)}
          distillingSop={distillingKey === `task:${activeDetailTask.id}`}
          notify={notify}
        />
      ) : null}

      {reviewTarget ? (
        <ReviewModal
          task={reviewTarget}
          busy={busyId === reviewTarget.id}
          onClose={() => setReviewTarget(null)}
          onSubmit={(approved, note, archiveToKnowledge) =>
            void handleReview(reviewTarget, approved, note, archiveToKnowledge)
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

      <PlaybookModal
        open={showPlaybook}
        onClose={() => {
          setShowPlaybook(false);
          setDistillDraft(null);
        }}
        bootstrap={bootstrap}
        initialDraft={distillDraft}
        notify={notify}
        onCreated={() => {
          void loadTasks();
          setDigestTick((n) => n + 1);
        }}
      />

      <AdvisorModal
        open={showAdvisor}
        onClose={() => setShowAdvisor(false)}
        bootstrap={bootstrap}
        notify={notify}
        onChanged={() => {
          void loadTasks();
          setDigestTick((n) => n + 1);
        }}
      />

      <ReviewInboxModal
        open={showReviewInbox}
        onClose={() => setShowReviewInbox(false)}
        notify={notify}
        onOpenTaskDetail={(task) => handleOpenDetail(task, "artifacts")}
        onOpenTaskReview={(task) => task.clarificationQuestion ? setClarifyTarget(task) : setReviewTarget(task)}
        onChanged={() => {
          void loadTasks();
          void loadInboxSummary();
          setDigestTick((n) => n + 1);
        }}
      />

      <TaskImportModal
        open={showImport}
        onClose={() => setShowImport(false)}
        notify={notify}
        onImported={() => {
          void loadTasks();
          void loadTags();
          setDigestTick((n) => n + 1);
        }}
      />

      <TaskExportModal
        open={showExport}
        onClose={() => setShowExport(false)}
        filter={filter}
        keyword={keyword}
        filteredTotal={total}
        allTotal={counts.all}
        notify={notify}
      />

      {clarifyTarget ? (
        <ClarificationModal
          task={clarifyTarget}
          busy={busyId === clarifyTarget.id}
          onClose={() => setClarifyTarget(null)}
          onSubmit={(answer, dispatchNow) =>
            void handleAnswerClarification(clarifyTarget, answer, dispatchNow)
          }
        />
      ) : null}
    </div>
  );
}
