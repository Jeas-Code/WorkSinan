import { useEffect, useMemo, useState } from "react";
import { ArrowDown, ArrowRight, ArrowUp, CheckCircle2, ClipboardCheck, FolderKanban, GripVertical, LayoutGrid, ListChecks, Activity, PackageCheck, Users, AlertTriangle, Target, ChartNoAxesCombined, Plus, RefreshCw } from "lucide-react";
import { api } from "../../lib/api";
import type { TaskBoardSummary } from "../../lib/types";
import type { WorkItem } from "../../lib/projects";
import { cn, errText } from "../../lib/utils";
import { Modal, PrimaryButton, ProgressBar, SecondaryButton } from "../../components/ui";
import { defaults, loadSetting, saveSetting, cardNames, moveCard, readLayout, stateLabel, summarize } from "./model";
import type { ViewProps, Layout, Mode, CardId } from "./model";

function Customize({ value, mode, close, save }: {
  value: Layout; mode: Mode; close: () => void; save: (layout: Layout) => void;
}) {
  const [draft, setDraft] = useState(value);
  const [drag, setDrag] = useState(-1);
  const move = (i: number, j: number) => setDraft({ ...draft, order: moveCard(draft.order, i, j) });
  return <Modal open title="自定义布局" description="拖动卡片或用上下按钮排序。两个视图分别保存。" onClose={close} width="max-w-lg"
    footer={<><SecondaryButton onClick={() => setDraft(defaults(mode))}>恢复默认</SecondaryButton>
      <SecondaryButton onClick={close}>取消</SecondaryButton>
      <PrimaryButton onClick={() => save(draft)}>保存布局</PrimaryButton></>}>
    <div className="flex items-center gap-2 pb-4 text-sm">
      显示密度
      {(["紧凑", "标准", "舒适"] as const).map(d => <button key={d} aria-pressed={draft.density === d}
        onClick={() => setDraft({ ...draft, density: d })} className={cn("rounded-lg px-3 py-1.5", d === draft.density && "bg-indigo-50 text-indigo-700")}>{d}</button>)}
    </div>
    {draft.order.map((key, i) => <div key={key} draggable onDragStart={() => setDrag(i)} onDragEnd={() => setDrag(-1)}
      onDragOver={e => e.preventDefault()} onDrop={e => { e.preventDefault(); move(drag, i); }}
      className="flex items-center gap-2 border-t border-slate-200 py-3 text-sm">
      <GripVertical size={16} className="cursor-move text-slate-400" />
      <label className="flex flex-1 items-center gap-2">
        <input type="checkbox" checked={!draft.hidden.includes(key)}
          disabled={!draft.hidden.includes(key) && draft.hidden.length === draft.order.length - 1}
          onChange={e => setDraft({ ...draft, hidden: e.target.checked ? draft.hidden.filter(k => k !== key) : [...draft.hidden, key] })} />
        {cardNames[key]}
      </label>
      <button className="rounded p-1 disabled:opacity-30" aria-label={"上移" + cardNames[key]} disabled={i === 0} onClick={() => move(i, i - 1)}><ArrowUp size={16} /></button>
      <button className="rounded p-1 disabled:opacity-30" aria-label={"下移" + cardNames[key]} disabled={i === draft.order.length - 1} onClick={() => move(i, i + 1)}><ArrowDown size={16} /></button>
    </div>)}
  </Modal>;
}

function Usage({ signal }: { signal: unknown }) {
  const [summary, setSummary] = useState<TaskBoardSummary>();
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    api.getTaskBoard().then(b => { if (live) { setSummary(b.summary); setError(""); } })
      .catch(e => { if (live) setError(errText(e)); });
    return () => { live = false; };
  }, [signal]);
  if (error || !summary) return <p className="text-xs">{error || "正在汇总…"} </p>;
  return <dl className="mt-3 grid grid-cols-2 gap-4">
    {[["累计执行", summary.totalRuns.toLocaleString() + " 次"], ["执行时长", (summary.totalExecSeconds / 3600).toFixed(1) + " 小时"],
    ["累计 Token", summary.totalTokens.toLocaleString()], ["估算费用", "$" + summary.totalCostUsd.toFixed(2)]]
      .map(([label, value]) => <div key={label}><dt className="text-xs text-slate-500">{label}</dt>
        <dd className="mt-1 text-base font-semibold tabular-nums">{value}</dd></div>)}
  </dl>;
}

const cardIcons = {
  actions: ListChecks, live: Activity, delivery: PackageCheck, portfolio: FolderKanban,
  team: Users, issues: AlertTriangle, objectives: Target, usage: ChartNoAxesCombined,
};

function CardIcon({ id }: { id: CardId }) {
  const Icon = cardIcons[id];
  const tone = id === "issues" ? "bg-rose-50 text-rose-700" :
    id === "actions" ? "bg-amber-50 text-amber-700" :
    id === "delivery" ? "bg-emerald-50 text-emerald-700" : "bg-indigo-50 text-indigo-600";
  return <span className={cn("rounded-lg p-1.5", tone)}><Icon size={16} aria-hidden /></span>;
}

function Line({ label, info, action, run }: { label: string; info: string; action: string; run: () => void }) {
  return <button onClick={run} className="ws-work-row group flex w-full items-center justify-between gap-3 rounded-lg px-2 text-left hover:bg-slate-50">
    <span className="min-w-0">
      <b className="block truncate font-medium text-slate-800" title={label}>{label}</b>
      <span className="mt-0.5 block truncate text-xs text-slate-500" title={info}>{info}</span>
    </span>
    <span className="flex shrink-0 items-center gap-1 text-xs font-medium text-indigo-700">
      {action}<ArrowRight size={13} className="transition-transform group-hover:translate-x-0.5" />
    </span>
  </button>;
}

export default function Workbench(props: ViewProps & { root: string }) {
  const { open, refresh, overview, employees, projects, root, notify } = props;
  const prefix = "worksinan.home." + root;
  const [mode, setMode] = useState<Mode>(() => loadSetting(prefix) === "overview" ? "overview" : "personal");
  const [layout, setLayout] = useState(() => readLayout(loadSetting(prefix + "." + mode), mode));
  const [show, setShow] = useState(false);
  const [more, setMore] = useState<CardId | null>(null);
  const [limit, setLimit] = useState(30);
  const select = (key: Mode) => {
    setMode(key);
    setLayout(readLayout(loadSetting(prefix + "." + key), key));
    if (!saveSetting(prefix, key)) notify("无法保存工作台视图", "error");
  };
  const { review, pending, activeGoals, approvals, decisions, total } = summarize(props);
  const activeProjects = projects.filter(p => !p.archived);
  const stats = useMemo(() => {
    const project = new Map<string, { done: number; count: number }>();
    const team = new Map<string, { run: number; wait: number; todo: number }>();
    for (const t of overview.items) {
      if (t.blocked === "cancelled") continue;
      if (t.projectId) {
        const stat = project.get(t.projectId) ?? { done: 0, count: 0 };
        stat.count++;
        if (t.status === "done") stat.done++;
        project.set(t.projectId, stat);
      }
      if (t.employeeId) {
        const stat = team.get(t.employeeId) ?? { run: 0, wait: 0, todo: 0 };
        if (t.status === "running") stat.run++;
        if (t.status === "waiting_review") stat.wait++;
        if (t.status === "todo") stat.todo++;
        team.set(t.employeeId, stat);
      }
    }
    return { project, team };
  }, [overview.items]);
  const sortedTeam = employees.filter(e => e.enabled).map(e => ({ e, ...(stats.team.get(e.id) ?? { run: 0, wait: 0, todo: 0 }) }))
    .sort((a, b) => b.run - a.run || b.wait - a.wait || b.todo - a.todo);
  const failures = overview.items.filter(t => t.status === "failed" && t.blocked !== "cancelled");
  const running = overview.items.filter(t => t.status === "running");
  const done = overview.items.filter(t => t.status === "done").sort((a, b) => (b.completedAt ?? "").localeCompare(a.completedAt ?? ""));
  const task = (item: WorkItem) => <Line key={item.id} label={item.title} action={item.question ? "回复并继续" : stateLabel(item)}
    info={item.question ? '待回复 · ' + item.question : [projects.find(p => p.id === item.projectId)?.name ?? "未归属", employees.find(e => e.id === item.employeeId)?.name, item.status === "done" ? item.completedAt ?? "完成时间未知" : item.updatedAt].filter(Boolean).join(" · ")}
    run={() => open(item.blocked === "pending_project" ? "projects" : "tasks", item.blocked === "pending_project" ? "pending" : item.id)} />;
  const cards: Record<CardId, { count: number; empty: string; list: (n: number) => React.ReactNode }> = {
    actions: {
      count: total, empty: "目前没有需要你处理的事项", list: n => <>
        {pending.length > 0 && <Line label="确认自动任务归属" info="未确认前暂停执行" action={pending.length + " 项"} run={() => open("projects", "pending")} />}
        {overview.conflicts > 0 && <Line label="事实冲突裁决" info="审核收件箱" action={overview.conflicts + " 项"} run={() => open("review")} />}
        {decisions.slice(0, n).map(d => <Line key={d.id} label={d.reason} info="目标待决策" action="前往回复" run={() => open("goals", d.goalId)} />)}
        {approvals.slice(0, n).map(g => <Line key={g.id} label={g.title} info="长期目标" action={g.planningPhase === "verifying" ? "待终验" : "待审批"} run={() => open("goals", g.id)} />)}
        {review.slice(0, n).map(task)}
      </>
    },
    live: { count: running.length, empty: "暂无任务执行中", list: n => running.slice(0, n).map(task) },
    delivery: { count: done.length, empty: "任务验收后，成果将在这里显示", list: n => done.slice(0, n).map(task) },
    issues: { count: failures.length, empty: "暂无失败任务", list: n => failures.slice(0, n).map(task) },
    objectives: {
      count: activeGoals.length, empty: "可从长期目标开始规划", list: n => activeGoals.slice(0, n).map(g => <Line key={g.id}
        label={g.title} info={g.status === "paused" ? "已暂停" : "推进中"} action={"阶段 " + (g.completedMilestones ?? 0) + "/" + (g.milestoneCount ?? 0)} run={() => open("goals", g.id)} />)
    },
    portfolio: {
      count: activeProjects.length, empty: "在项目空间中归类已有工作", list: n => activeProjects.slice(0, n).map(p => {
        const { done, count } = stats.project.get(p.id) ?? { done: 0, count: 0 };
        return <button key={p.id} onClick={() => open("projects", p.id)} className="ws-work-row block w-full rounded-lg px-2 hover:bg-slate-50">
          <span className="mb-2 flex items-center justify-between gap-2"><b className="truncate font-medium">{p.name}</b>
            <span className="shrink-0 text-xs text-slate-500">已完成 {done} / {count}</span></span>
          <ProgressBar value={count ? 100 * done / count : 0} />
        </button>;
      })
    },
    team: {
      count: sortedTeam.length, empty: "暂无启用的员工", list: n => sortedTeam.slice(0, n).map(({ e, run, wait, todo }) => <Line key={e.id} label={e.name}
        info={e.role} action={run + " 执行 · " + wait + " 待审 · " + todo + " 待办"} run={() => open("employees", e.id)} />)
    },
    usage: { count: 1, empty: "", list: () => <Usage signal={overview.items} /> },
  };
  const personal = mode === "personal";
  const metrics: Array<[string, number, () => void, string]> = personal ? [
    ["待我处理", total, () => setMore("actions"), "text-amber-600"], ["执行中", overview.running, () => setMore("live"), "text-indigo-600"],
    ["今日交付", overview.today, () => open("deliveries", "today"), "text-emerald-600"], ["失败任务", failures.length, () => setMore("issues"), "text-rose-600"]] : [
    ["活跃项目", activeProjects.length, () => open("projects"), "text-indigo-600"],
    ["在岗员工", sortedTeam.length, () => setMore("team"), "text-emerald-600"],
    ["未结目标", activeGoals.length, () => open("goals"), "text-amber-600"],
    ["待我处理", total, () => setMore("actions"), "text-indigo-600"]];
  const content = (key: CardId, count: number) => cards[key].count ? cards[key].list(count) :
    <p className="flex items-center gap-2 px-2 py-6 text-sm text-slate-500"><CheckCircle2 size={16} />{cards[key].empty}</p>;
  return <div className="ws-workbench h-full overflow-y-auto px-6 py-6" data-density={layout.density}>
    <div className="mx-auto max-w-7xl space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div><h1 className="text-xl font-semibold text-slate-900">工作台</h1>
          <p className="mt-1 text-xs text-slate-500">{new Date().toLocaleDateString("zh-CN", { month: "long", day: "numeric", weekday: "long" })} · 全部项目</p></div>
        <div className="flex gap-2">
          <SecondaryButton onClick={refresh}><RefreshCw size={14} />刷新</SecondaryButton>
          <SecondaryButton onClick={() => open("review")}><ClipboardCheck size={14} />审核收件箱</SecondaryButton>
          <PrimaryButton onClick={() => open("create")}><Plus size={15} />新建待办</PrimaryButton>
        </div>
      </div>
      <div className="flex items-center justify-between">
        <div className="inline-flex gap-1 rounded-xl border border-slate-200 bg-white/80 p-1">
          {(["personal", "overview"] as const).map(key => <button key={key} aria-pressed={mode === key} onClick={() => select(key)}
            className={cn("rounded-lg px-4 py-2 text-[13px] font-medium", mode === key ? "bg-indigo-600 text-white" : "text-slate-600 hover:bg-slate-100")}>
            {key === "personal" ? "我的工作" : "经营总览"}</button>)}
        </div>
        <button onClick={() => setShow(true)} className="flex items-center gap-1.5 rounded-lg px-2 py-2 text-xs text-slate-600 hover:bg-white"><LayoutGrid size={15} />自定义布局</button>
      </div>
      <div className="ws-glass-card grid grid-cols-4 divide-x divide-slate-200 overflow-hidden rounded-xl border border-slate-200">
        {metrics.map(([title, count, run, tone]) => <button key={title} onClick={run} className="flex flex-col items-start gap-1 px-5 py-4 hover:bg-slate-50">
          <span className="flex w-full items-center justify-between text-xs text-slate-500">{title}<ArrowRight size={13} /></span>
          <b className={cn("text-2xl font-semibold tabular-nums", count ? tone : "text-slate-500")}>{count.toLocaleString()}</b>
        </button>)}
      </div>
      {!overview.items.length && <div className="flex flex-wrap items-center gap-3 rounded-xl border border-indigo-200 bg-indigo-50 p-4 text-sm">
        <FolderKanban size={18} /> 从第一个项目开始，或直接创建临时工作。
        <SecondaryButton onClick={() => open("projects")}>创建项目</SecondaryButton>
        <SecondaryButton onClick={() => open("monitor")}>检查工具</SecondaryButton>
      </div>}
      <div className="grid grid-cols-1 items-stretch gap-4 lg:grid-cols-2">
        {layout.order.filter(key => !layout.hidden.includes(key)).map(key => <section key={key} className="ws-glass-card min-w-0 rounded-xl border border-slate-200 p-4">
          <div className="mb-1 flex items-center justify-between gap-2 border-b border-slate-200 px-1 pb-3">
            <h2 className="flex items-center gap-2 text-sm font-semibold text-slate-900"><CardIcon id={key} />{cardNames[key]}</h2>
            <button className="text-xs text-indigo-600" onClick={() => {
              if (key === "usage") open("board");
              else if (key === "delivery") open("deliveries");
              else { setLimit(30); setMore(key); }
            }}>{key === "usage" ? "统计看板" : "全部 " + cards[key].count} →</button>
          </div>
          {content(key, 4)}
        </section>)}
      </div>
    </div>
    {show && <Customize value={layout} mode={mode} close={() => setShow(false)} save={next => {
      if (!saveSetting(prefix + "." + mode, JSON.stringify(next))) notify("布局只在本次会话生效", "error");
      setLayout(next); setShow(false);
    }} />}
    {more && <Modal open onClose={() => { setMore(null); setLimit(30); }} title={cardNames[more]}>
      {content(more, limit)}
      {cards[more].count > limit && <SecondaryButton onClick={() => setLimit(v => v + 30)}>加载更多</SecondaryButton>}
    </Modal>}
  </div>;
}
