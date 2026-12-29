import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import { ArrowRight, ChevronLeft, ChevronRight } from "lucide-react";
import { Modal, PrimaryButton, SecondaryButton, inputClass } from "../../components/ui";
import { api } from "../../lib/api";
import { projectsApi, type Project } from "../../lib/projects";
import type { DigitalEmployee, TaskExportFormat, TaskExportResult, TaskItem, ToastTone } from "../../lib/types";
import { cn, errText, TASK_STATUS_META } from "../../lib/utils";
import { blockedReason, byDate, canReview, lane, lanes, loadSnapshot, localDateKey, monthGrid, type BatchKind } from "./taskViewHelpers";

type Props = {
  open: boolean;
  onClose: () => void;
  onOpen: (task: TaskItem) => void;
  onReview: (task: TaskItem) => void;
  notify: (message: string, tone?: ToastTone) => void;
  onChanged: () => void;
};

const operations: Record<BatchKind, string> = {
  dispatch: "派发待办", retry: "重试失败任务", move: "转移项目", archive: "沉淀至知识库",
  employee: "改派员工", addTag: "添加标签", removeTag: "移除标签", export: "导出所选任务",
};
const tabs = ["状态看板", "计划日历", "时间轴", "依赖图"];
const pageSize = 120;
const control = inputClass + " w-auto max-w-48 py-1.5 text-xs";
type Preview = { item: TaskItem; reason: string };

export function TaskViews({ open, onClose, onOpen, onReview, notify, onChanged }: Props) {
  const [tasks, setTasks] = useState<TaskItem[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [tab, setTab] = useState(tabs[0]);
  const [filter, setFilter] = useState("");
  const [project, setProject] = useState("");
  const [status, setStatus] = useState("");
  const [month, setMonth] = useState(() => new Date());
  const [page, setPage] = useState(1);
  const [checked, setChecked] = useState<string[]>([]);
  const [action, setAction] = useState<BatchKind>("dispatch");
  const [target, setTarget] = useState("");
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [employee, setEmployee] = useState("");
  const [tag, setTag] = useState("");
  const [format, setFormat] = useState<TaskExportFormat>("json");
  const [preview, setPreview] = useState<Preview[]>([]);
  const [receipts, setReceipts] = useState<Array<{ task: TaskItem; error: string }>>([]);
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const sequence = useRef(0);
  const executing = useRef(false);
  const load = useCallback(async () => {
    const seq = ++sequence.current;
    setLoading(true);
    setError("");
    try {
      const [items, teams, people] = await Promise.all([
        loadSnapshot(offset => api.listTasks({ offset, limit: 500 }), () => seq !== sequence.current),
        projectsApi.list(), api.listEmployees(true),
      ]);
      if (seq === sequence.current) {
        setTasks(items);
        setProjects(teams);
        setEmployees(people.filter(person => person.enabled));
      }
    } catch (e) {
      if (seq === sequence.current) setError(errText(e));
    } finally {
      if (seq === sequence.current) setLoading(false);
    }
  }, []);
  useEffect(() => {
    if (!open) return;
    setTasks([]);
    setChecked([]);
    setPreview([]);
    setReceipts([]);
    void load();
    const request = sequence;
    return () => { request.current++; };
  }, [open, load]);

  const taskMap = useMemo(() => new Map(tasks.map(t => [t.id, t])), [tasks]);
  const projectMap = useMemo(() => new Map(projects.map(p => [p.id, p])), [projects]);
  const today = localDateKey(new Date());
  const dates = useMemo(() => monthGrid(month), [month]);
  const visible = useMemo(() => {
    const query = filter.trim().toLowerCase();
    return tasks.filter(t => {
      if (project && project !== (t.projectId || "none")) return false;
      if (status && lane(t) !== status) return false;
      if (query && ![t.id, t.title, t.description, t.assignedTool, ...t.tags].join(" ").toLowerCase().includes(query)) return false;
      return tab !== "计划日历" || !t.scheduledAt || dates.includes(t.scheduledAt);
    });
  }, [filter, project, status, tab, tasks, dates]);
  const rows = useMemo(() => {
    const items = tab === "时间轴"
      ? [...visible].sort((a,b) => (a.scheduledAt || "z").localeCompare(b.scheduledAt || "z", "en"))
      : visible;
    return items.slice(0, pageSize * page);
  }, [page, tab, visible]);
  const calendar = useMemo(() => byDate(rows), [rows]);
  const selection = new Set(checked);
  const chosen = rows.filter(t => selection.has(t.id));
  const resetSelection = () => { setChecked([]); setPage(1); setReceipts([]); };
  const isTag = action === "addTag" || action === "removeTag";
  const chosenEmployee = employees.find(person => person.id === employee);
  const value = isTag ? tag.trim() : employee;
  const taskHint = action === "move" ? "目标项目：" + projectMap.get(target)?.name
    : action === "employee" ? `改派至 ${chosenEmployee?.name}，同时使用其绑定工具。保留原工作目录与验收要求。`
    : isTag ? `标签：${tag.trim()}，保留其他标签。`
    : action === "export" ? `导出 ${format.toUpperCase()} 清单，不含附件文件。请选择可信的保存位置。` : "";
  const needValue = (action === "move" && !projects.some(p => p.id === target && !p.archived)) ||
    (isTag && !tag.trim()) || (action === "employee" && !chosenEmployee);
  const prepare = () => {
    if (!chosen.length) return;
    setPreview(chosen.map(item => ({
      item,
      reason: action === "move" && item.projectId === target
        ? "已在目标项目" : blockedReason(item, action, !!projectMap.get(item.projectId ?? "")?.archived, value),
    })));
  };

  const run = async () => {
    if (executing.current) return;
    executing.current = true;
    setBusy(true);
    const results: typeof receipts = [];
    try {
      if (action === "export") {
        const extension = format === "markdown" ? "md" : format;
        const path = await saveDialog({
          title: "导出所选任务",
          defaultPath: `worksinan-selected-${today}.${extension}`,
          filters: [{ name: format.toUpperCase(), extensions: [extension] }],
        });
        if (!path) return;
        const result = await invoke<TaskExportResult>("export_tasks", {
          path, format,
          selected: preview.map(({item}) => [item.id, item.revision ?? 0]),
        });
        if (result.exportedCount !== preview.length) throw new Error("导出数量不符，请检查文件");
        setPreview([]);
        setChecked([]);
        setReceipts([]);
        notify(`已导出 ${result.exportedCount} 项至 ${result.path}`, "success");
        return;
      }
      const latest = await api.tasksById(preview.map(({item}) => item.id));
      const current = new Map(latest.map(item => [item.id, item]));
      for (const { item: task, reason } of preview) {
        if (reason) {
          results.push({ task, error: reason });
          continue;
        }
        try {
          const now = current.get(task.id);
          if (!now || now.status !== task.status || now.revision !== task.revision ||
              now.updatedAt !== task.updatedAt || now.projectId !== task.projectId || now.blocked) {
            throw new Error("任务已变化，请刷新核对");
          }
          if (action === "move") await projectsApi.assign([task.id], target, false);
          else if (action === "archive") await api.archiveTaskToKnowledge(task.id);
          else if (action === "employee" || isTag) {
            await invoke<void>("edit_task_field", {
              id: task.id, revision: task.revision ?? 0, field: action, value,
            });
          }
          else await api.dispatchTask(task.id, task.assignedTool);
          results.push({ task, error: "" });
        } catch (e) {
          results.push({ task, error: errText(e) });
        }
      }
      const failed = results.filter(r => r.error);
      setChecked(failed.map(r => r.task.id));
      setReceipts(results);
      setPreview([]);
      notify(`已处理 ${results.length - failed.length} 项，${failed.length} 项未执行或失败`, failed.length ? "info" : "success");
      onChanged();
      await load();
    } catch (e) {
      notify(errText(e), "error");
    } finally {
      executing.current = false;
      setBusy(false);
    }
  };

  const review = (task: TaskItem) => {
    if (!canReview(task)) {
      notify("只有等待验收的交付可以进入审核。", "info");
      return;
    }
    onClose();
    onReview(task);
  };
  const show = (task: TaskItem) => { onClose(); onOpen(task); };
  const tile = (task: TaskItem) => (
    <div key={task.id} draggable={canReview(task)}
      onDragStart={e => e.dataTransfer.setData("application/x-worksinan-task", task.id)}
      className={cn("rounded-lg border bg-white p-2 text-xs shadow-sm", selection.has(task.id) ? "border-indigo-500" : "border-slate-200")}>
      <div className="flex items-start gap-1.5">
        <input type="checkbox" checked={selection.has(task.id)} aria-label={`选择任务 ${task.title}`}
          disabled={busy} className="mt-0.5 accent-indigo-600"
          onChange={e => setChecked(e.target.checked ? [...checked, task.id] : checked.filter(id => id !== task.id))} />
        <button onClick={() => show(task)} className="line-clamp-2 break-all text-left font-medium text-slate-800 hover:text-indigo-700"
          title={task.title}>{task.title}</button>
      </div>
      <div className="mt-1.5 flex flex-wrap items-center gap-1 text-slate-500">
        <span className={cn("rounded px-1", TASK_STATUS_META[task.status].badge)}>{lane(task)}</span>
        <span className="max-w-32 truncate">{projectMap.get(task.projectId ?? "")?.name ?? (task.projectId ? "所属项目" : "未归属")}</span>
        {task.clarificationQuestion && <button className="text-amber-800 hover:underline" onClick={() => { onClose(); onReview(task); }}>回复</button>}
        {canReview(task) && <button className="text-indigo-700 hover:underline" onClick={() => review(task)}>验收</button>}
      </div>
      {task.blocked && <p className="mt-1 text-amber-700">{blockedReason(task, "dispatch", false)}</p>}
    </div>
  );
  const unscheduled = calendar.get("未排期") ?? [];
  const changeMonth = (by: number) => {setMonth(new Date(month.getFullYear(), month.getMonth() + by, 1)); resetSelection();};
  const checkAll = chosen.length > 0 && chosen.length === rows.length;
  const allowed = preview.filter(row => !row.reason).length;

  return <>
    <Modal open={open} width="max-w-7xl" title="任务视图"
      description="切换视图保留筛选。拖动待验收卡片到已完成列可发起审核。排期仅用于展示。"
      onClose={() => { if (!busy) onClose(); }}
      footer={<>
        <label className="mr-auto flex items-center gap-2 text-xs text-slate-600">
          <input type="checkbox" checked={checkAll} disabled={!rows.length || busy || loading || !!error}
            onChange={() => setChecked(checkAll ? [] : rows.map(t => t.id))} />
          选择已显示的 {rows.length} 项
        </label>
        <select className={control} aria-label="批量操作" value={action} onChange={e => setAction(e.target.value as BatchKind)}>
          {Object.entries(operations).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
        </select>
        {action === "move" && <select value={target} onChange={e => setTarget(e.target.value)} className={control} aria-label="转移至项目">
          <option value="">请选择项目</option>
          {projects.filter(p => !p.archived).map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
        </select>}
        {action === "employee" && <select value={employee} onChange={e => setEmployee(e.target.value)}
          className={control} aria-label="选择接手员工">
          <option value="">选择接手员工</option>
          {employees.map(person => <option key={person.id} value={person.id}>
            {person.name} · {person.runtimeMode === "cloud_llm" ? "云端" : person.toolKey ?? "未绑定工具"}
          </option>)}
        </select>}
        {isTag && <input value={tag} onChange={e => setTag(e.target.value)} className={control}
          aria-label="标签名" placeholder="输入一个标签名" />}
        {action === "export" && <select value={format} onChange={e => setFormat(e.target.value as TaskExportFormat)}
          className={control} aria-label="导出格式">
          <option value="json">JSON</option>
          <option value="csv">CSV</option>
          <option value="markdown">Markdown</option>
        </select>}
        <PrimaryButton onClick={prepare} disabled={!chosen.length || loading || !!error || busy || needValue}>
          预览（{chosen.length}）
        </PrimaryButton>
      </>}>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        {tabs.map(view => <button key={view} aria-pressed={tab === view}
          onClick={() => { setTab(view); resetSelection(); }}
          className="rounded-lg px-3 py-2 text-sm text-slate-600 aria-pressed:bg-indigo-100 aria-pressed:font-semibold aria-pressed:text-indigo-800">
          {view}
        </button>)}
        <input type="search" className={control} placeholder="搜索标题、ID、描述…" value={filter}
          onChange={e => { setFilter(e.target.value); resetSelection(); }} />
        <select className={control} aria-label="按项目筛选" value={project}
          onChange={e => { setProject(e.target.value); resetSelection(); }}>
          <option value="">全部项目</option><option value="none">未归属</option>
          {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
        </select>
        <select className={control} aria-label="按状态筛选" value={status}
          onChange={e => { setStatus(e.target.value); resetSelection(); }}>
          <option value="">全部状态</option>
          {lanes.map(name => <option key={name}>{name}</option>)}
        </select>
        <SecondaryButton onClick={() => { setChecked([]); void load(); }} disabled={loading}>刷新</SecondaryButton>
      </div>
      {receipts.length > 0 && <details open className="mb-4 rounded-lg border p-3 text-xs">
        <summary>批量结果 · 成功项已取消选择</summary>
        {receipts.map(r => <p className={r.error ? "text-rose-700" : "text-emerald-700"} key={r.task.id}>
          {r.task.title} · {r.error || "已处理"}
        </p>)}
      </details>}
      {loading ? <p role="status">加载全部任务…</p> : error ? <p role="alert" className="text-rose-600">{error}</p> :
        tab === "计划日历" ? <>
          <div className="mb-3 flex items-center gap-2">
            <button aria-label="上月" onClick={() => changeMonth(-1)}><ChevronLeft size={18}/></button>
            <strong>{month.getFullYear()} 年 {month.getMonth() + 1} 月</strong>
            <button aria-label="下月" onClick={() => changeMonth(1)}><ChevronRight size={18}/></button>
            <button className="ml-2 text-xs text-indigo-700" onClick={() => { setMonth(new Date()); resetSelection(); }}>本月</button>
          </div>
          <div className="grid grid-cols-7 gap-1 text-xs">
            {Array.from("一二三四五六日").map(day => <span key={day} className="text-center text-slate-500">周{day}</span>)}
            {dates.map((day,i) => <div key={day ?? i} className={cn("min-h-16 space-y-1 rounded-lg p-1", day === today ? "bg-indigo-100" : "bg-slate-50")}>
              {day && <><b>{Number(day.slice(-2))}</b>{calendar.get(day)?.map(tile)}</>}
            </div>)}
          </div>
          {unscheduled.length > 0 && <><h3 className="my-3 text-sm font-medium">未排期</h3>
            <div className="grid grid-cols-3 gap-2">{unscheduled.map(tile)}</div></>}
        </> : !rows.length ? <p className="py-8 text-center text-slate-500">没有匹配的任务</p> :
          tab === "状态看板" ? <div className="grid grid-cols-6 gap-2">
            {lanes.map(name => {
              const items = rows.filter(task => lane(task) === name);
              return <section key={name} className="min-h-44 space-y-2 rounded-xl bg-slate-50 p-2"
                onDragOver={e => { if(name === "已完成" && e.dataTransfer.types.includes("application/x-worksinan-task")) e.preventDefault(); }}
                onDrop={e => {
                  e.preventDefault();
                  const task = taskMap.get(e.dataTransfer.getData("application/x-worksinan-task"));
                  if (task && name === "已完成") review(task);
                }}>
                <h3 className="text-xs font-semibold text-slate-600">{name} · {items.length}</h3>
                {items.map(tile)}
              </section>;
            })}
          </div> : tab === "时间轴" ? <div className="space-y-4 pl-2">
            {[...calendar].map(([date, items]) => <section key={date} className="relative border-l-2 border-indigo-200 pl-5">
              <span className="absolute -left-1.5 top-1 h-2.5 w-2.5 rounded-full bg-indigo-500"/>
              <h3 className="mb-2 text-sm font-semibold text-indigo-800">{date}{date === today && " · 今天"}</h3>
              <div className="grid grid-cols-3 gap-2">{items.map(tile)}</div>
            </section>)}
          </div> : <div className="space-y-2">
            {rows.map(t => <div key={t.id} className="grid grid-cols-[1fr_2rem_1fr] items-center gap-2 border-b py-2">
              <div className="space-y-1 text-xs">
                {t.dependsOn?.length ? t.dependsOn.map(id => {
                  const dep = taskMap.get(id);
                  const visibleDep = dep && dep.projectId === t.projectId ? dep : null;
                  return <button key={id} disabled={!visibleDep} onClick={() => visibleDep && show(visibleDep)}
                    className="flex w-full items-center gap-2 rounded-lg bg-slate-100 p-2 text-left hover:bg-indigo-50">
                    <b>{t.weakDependsOn?.includes(id) ? "弱" : "强"}依赖</b>
                    <span className="min-w-0 flex-1 truncate">{visibleDep?.title ?? "缺失或不可见"}</span>
                    {visibleDep && lane(visibleDep)}
                  </button>;
                }) : <span className="text-slate-500">没有前置任务</span>}
              </div>
              <ArrowRight size={18} className="text-slate-400" />{tile(t)}
            </div>)}
          </div>}
      {!loading && !error && rows.length < visible.length && <div className="mt-4 text-center">
        <SecondaryButton onClick={() => setPage(p => p + 1)}>显示更多（已显示 {rows.length} / {visible.length}）</SecondaryButton>
      </div>}
    </Modal>
    <Modal open={open && preview.length > 0} title={`确认${operations[action]}`}
      description={`当前选择已冻结。可执行 ${allowed} 项，跳过 ${preview.length - allowed} 项。${taskHint}`}
      onClose={() => { if (!busy) setPreview([]); }}
      footer={<>
        <SecondaryButton disabled={busy} onClick={() => setPreview([])}>取消</SecondaryButton>
        <PrimaryButton disabled={!allowed || busy} onClick={() => void run()}>{busy ? "处理中…" : `执行 ${allowed} 项`}</PrimaryButton>
      </>}>
      {preview.map(p => <div key={p.item.id} className="flex justify-between gap-3 border-b py-2 text-sm">
        <span>{p.item.title}
          <small className="ml-2 text-slate-500">
            {projectMap.get(p.item.projectId ?? "")?.name ?? "未归属"}
            {action === "employee" && ` · 原执行人 ${employees.find(person => person.id === p.item.employeeId)?.name ?? "未分配"}`}
          </small>
        </span><span className={p.reason ? "text-amber-800" : "text-emerald-700"}>{p.reason || "可执行，提交时复查"}</span>
      </div>)}
    </Modal>
  </>;
}
