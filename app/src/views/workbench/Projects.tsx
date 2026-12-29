import { useCallback, useEffect, useState } from "react";
import { Archive, FolderOpen, FolderPlus, RefreshCw, RotateCcw, Search, ShieldCheck } from "lucide-react";
import { open as chooseFolder } from "@tauri-apps/plugin-dialog";
import { Field, inputClass, Modal, PrimaryButton, SecondaryButton } from "../../components/ui";
import { projectsApi, type AutonomyMode, type Grant, type Project, type ProjectDocument } from "../../lib/projects";
import { api } from "../../lib/api";
import { useTauriEvent } from "../../lib/useTauriEvent";
import { cn, errText } from "../../lib/utils";
import { useConfirm } from "../../lib/confirm";
import { Comparison, MigrationPreview } from "./MigrationPreview";
import { modes, stateLabel, type ViewProps } from "./model";

function ModePicker({ value, change, disabled }: { value: AutonomyMode; change: (v: AutonomyMode) => void; disabled?: boolean }) {
  return <select aria-label="自治模式" className={inputClass + " max-w-40"} disabled={disabled} value={value} onChange={e => change(e.target.value as AutonomyMode)}>
    {Object.entries(modes).map(([key, name]) => <option key={key} value={key}>{name}模式</option>)}
  </select>;
}

function Documents({ project, projects, notify }: Pick<ViewProps, "projects" | "notify"> & { project: Project | null }) {
  const [docs, setDocs] = useState<ProjectDocument[]>([]);
  const [grants, setGrants] = useState<Grant[]>([]);
  const [selected, setSelected] = useState<ProjectDocument | null>(null);
  const [target, setTarget] = useState("");
  const [mode, setMode] = useState<Grant["mode"]>("fixed");
  const [query, setQuery] = useState("");
  const [limit, setLimit] = useState(30);
  const [tick, setTick] = useState(0);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const reload = useCallback(() => setTick(x => x + 1), []);
  useTauriEvent("documents-changed", reload, { debounceMs: 300 });
  useTauriEvent("projects-changed", reload, { debounceMs: 300 });
  useEffect(() => {
    let live = true;
    Promise.all([projectsApi.documents(), projectsApi.grants()]).then(([d, g]) => {
      if (live) { setDocs(d); setGrants(g); setError(""); }
    }).catch(e => { if (live) setError(errText(e)); }).finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [tick]);
  const candidates = projects.filter(p => p.id !== project?.id && !p.archived);
  const visible = docs.filter(d => (d.projectId ?? null) === (project?.id ?? null) && d.title.toLowerCase().includes(query.toLowerCase()));
  const existing = grants.find(g => g.id === selected?.id && g.projectId === target);
  const submit = async (revoke: boolean) => {
    if (!selected || !target || busy) return;
    setBusy(true);
    try {
      if (project) await projectsApi.share(selected.id, target, revoke ? "revoke" : mode);
      else await projectsApi.assignDocument(selected.id, target);
      setSelected(null); reload();
      notify(project ? (revoke ? "已撤销共享" : "已更新共享授权") : "资料已归入项目", "success");
    } catch (e) { notify(errText(e), "error"); } finally { setBusy(false); }
  };
  if (error) return <p className="text-sm text-rose-600">{error} <button onClick={reload}>重试</button></p>;
  return <>
    <input className={inputClass} placeholder="搜索资料标题…" value={query} onChange={e => { setQuery(e.target.value); setLimit(30); }} />
    {!visible.length && <p className="py-8 text-center text-sm text-slate-500">{loading ? "加载中…" : "没有匹配的资料"}</p>}
    {visible.slice(0, limit).map(d => <div key={d.id} className="flex items-center gap-3 border-b border-slate-200 py-3">
      <div className="min-w-0 flex-1"><b className="block truncate text-sm font-medium">{d.title}</b>
        <span className="block truncate text-xs text-slate-500">{d.relPath}</span>
        {grants.filter(g => g.id === d.id).map(g => <span key={g.projectId} className="mr-2 text-xs text-indigo-600">已共享至 {projects.find(p => p.id === g.projectId)?.name} · {g.mode === "fixed" ? "固定版本" : "跟随更新"}</span>)}
      </div>
      <SecondaryButton onClick={() => api.openDocument(d.relPath).catch(e => notify(errText(e), "error"))}>打开</SecondaryButton>
      {!project?.archived && <SecondaryButton disabled={!candidates.length} title={candidates.length ? "" : "请先创建可用的目标项目"}
        onClick={() => { setSelected(d); setTarget(candidates[0]?.id ?? ""); setMode("fixed"); }}>{project ? "管理共享" : "指定项目"}</SecondaryButton>}
    </div>)}
    {visible.length > limit && <SecondaryButton onClick={() => setLimit(n => n + 30)}>加载更多</SecondaryButton>}
    {selected && <Modal open title={project ? "跨项目共享" : "资料归属"} description={selected.title} width="max-w-lg" onClose={() => { if (!busy) setSelected(null); }}
      footer={<>{existing && <SecondaryButton disabled={busy} onClick={() => void submit(true)}>撤销共享</SecondaryButton>}
        <PrimaryButton disabled={busy || !target} onClick={() => void submit(false)}>{project ? "确认共享" : "确认归属"}</PrimaryButton></>}>
      <Field label="目标项目"><select value={target} onChange={e => { setTarget(e.target.value); setMode("fixed"); }} className={inputClass}>
        {candidates.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}</select></Field>
      {project && <div className="mt-4 space-y-3 text-sm">
        <Field label="共享版本" hint={existing ? "当前为" + (existing.mode === "fixed" ? "固定版本" : "跟随更新") : undefined}>
          <select className={inputClass} value={mode} onChange={e => setMode(e.target.value as Grant["mode"])}>
            <option value="fixed">固定本次授权的版本</option><option value="live">自动跟随更新</option>
          </select>
        </Field>
        <Comparison key={selected.id + ":" + target} id={selected.id} target={target} existing={existing} />
        <p className="rounded-lg bg-amber-50 p-3 text-xs leading-5 text-amber-800">{mode === "fixed" ? "再次确认将以当前正文更新授权。" : "后续正文变更也会共享，请先检查资料内容。"}撤销不能收回已经导出的内容。</p>
      </div>}
    </Modal>}
  </>;
}

export default function Projects(props: ViewProps & { initial?: string }) {
  const { projects, overview, open, notify, refresh, initial } = props;
  const confirm = useConfirm();
  const [id, setId] = useState(initial ?? "");
  const project = projects.find(p => p.id === id) ?? null;
  const [query, setQuery] = useState("");
  const [limit, setLimit] = useState(40);
  const [docs, setDocs] = useState(false);
  const [ids, setIds] = useState<string[]>([]);
  const [target, setTarget] = useState("");
  const [preview, setPreview] = useState(false);
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [dir, setDir] = useState("");
  const [mode, setMode] = useState<AutonomyMode>("smart");
  const [blockers, setBlockers] = useState<string[] | null>(null);
  const [archiveError, setArchiveError] = useState("");
  const [busy, setBusy] = useState(false);
  const [remember, setRemember] = useState(true);
  const active = projects.filter(p => !p.archived && p.id !== project?.id);
  const targetId = active.some(p => p.id === target) ? target : active[0]?.id ?? "";
  const eligible = (t: typeof overview.items[number]) => !t.goalId && !t.topicId && t.status !== "running" && t.blocked !== "cancelled";
  const options = overview.items.filter(t => id === "pending" ? t.blocked === "pending_project" : project ? t.projectId === project.id : !t.projectId);
  const filtered = options.filter(t => t.title.toLowerCase().includes(query.trim().toLowerCase()));
  const checked = new Set(ids);
  const selected = options.filter(t => eligible(t) && checked.has(t.id));
  const pending = selected.some(t => t.blocked === "pending_project");
  const switchTo = (key: string) => {
    open("projects",key||undefined);
    setId(key); setQuery(""); setLimit(40); setIds([]); setDocs(false); setTarget(""); setBlockers(null);
  };
  const run = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try { await action(); refresh(); } catch (e) { notify(errText(e), "error"); } finally { setBusy(false); }
  };
  const assign = async () => {
    if (!targetId || !selected.length) return;
    const accepted = await confirm({
      title: "确认任务归属", message:
        selected.length + " 项工作将归入「" + active.find(p => p.id === targetId)?.name + "」。" +
        (pending && remember ? "同时记住对应来源，后续符合条件的任务可以自动执行。" : "") +
        "\n" + selected.slice(0, 6).map(t => "· " + t.title).join("\n") + (selected.length > 6 ? "\n…" : "")
    });
    if (!accepted) return;
    await projectsApi.assign(selected.map(t => t.id), targetId, pending && remember);
    setIds([]); notify("已更新项目归属", "success");
  };
  const create = async () => {
    const p = await projectsApi.create(name.trim(), dir.trim() || null, mode);
    setName(""); setDir(""); setMode("smart"); setCreating(false); switchTo(p.id); notify("项目已创建", "success");
  };
  const archive = async (preview: boolean) => {
    if (!project) return;
    setArchiveError("");
    let issues: string[];
    try {
      issues = await projectsApi.archive(project.id, preview);
    } catch (e) {
      setBlockers([]); setArchiveError(errText(e)); return;
    }
    if (!preview && !issues.length) { setBlockers(null); notify("项目已归档", "success"); }
    else setBlockers(issues);
  };
  const navigation = [{ id: "", name: "未归属工作" }, { id: "pending", name: "待确认来源" }, ...projects];
  return <div className="flex h-full min-w-0 flex-col">
    <header className="flex items-center justify-between gap-3 border-b border-slate-200 bg-white/85 px-6 py-5">
      <h1 className="text-xl font-semibold">项目空间</h1>
      <div className="flex gap-2"><SecondaryButton onClick={refresh}><RefreshCw size={14} />刷新</SecondaryButton>
        <PrimaryButton onClick={() => setCreating(true)}><FolderPlus size={15} />新建项目</PrimaryButton></div>
    </header>
    <div className="flex min-h-0 flex-1">
      <aside className="w-48 shrink-0 overflow-y-auto border-r border-slate-200 p-3">
        {navigation.map(p => <button key={p.id} disabled={busy} onClick={() => switchTo(p.id)}
          className={cn("mb-1 block w-full truncate rounded-lg px-3 py-2.5 text-left text-[13px]", id === p.id ? "bg-indigo-50 font-semibold text-indigo-700" : "hover:bg-slate-100")}>
          {"archived" in p && p.archived ? "已归档 · " : ""}{p.name}
        </button>)}
      </aside>
      <div className="min-w-0 flex-1 overflow-auto p-5" key={id}>
        <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
          <div className="min-w-0">
            <h2 className="truncate text-lg font-semibold">{navigation.find(p => p.id === id)?.name ?? "未归属工作"}</h2>
            <p className="mt-1 truncate text-xs text-slate-500">{project?.workDir ?? (project ? "未指定工作目录" : "建议仅供参考，核对归属后再确认。")}</p>
          </div>
          {project && <div className="flex items-center gap-2">
            <ModePicker value={project.mode} disabled={busy || project.archived} change={v => void run(() => projectsApi.configure(id, v))} />
            {project.archived ? <SecondaryButton disabled={busy} onClick={() => void run(async () => {
              if (await confirm("确认恢复此项目？请重新核对需要启动的自动化规则。")) await projectsApi.restore(id);
            })}><RotateCcw size={14} />恢复</SecondaryButton> :
              <SecondaryButton disabled={busy} onClick={() => void run(() => archive(true))}><Archive size={14} />归档检查</SecondaryButton>}
          </div>}
        </div>
        <div className="mb-4 flex flex-wrap items-center gap-2">
          <SecondaryButton onClick={() => setDocs(false)} className={cn(!docs && "text-indigo-700")}>任务 {options.length}</SecondaryButton>
          {id !== "pending" && <SecondaryButton onClick={() => setDocs(true)} className={cn(docs && "text-indigo-700")}><ShieldCheck size={14} />资料与共享</SecondaryButton>}
          {!id && <SecondaryButton onClick={() => setPreview(true)}>智能归类预览</SecondaryButton>}
          {project && <SecondaryButton onClick={() => open("deliveries", project.id)}>交付成果</SecondaryButton>}
          {id !== "pending" && <SecondaryButton onClick={() => open("goals", project ? "project:" + project.id : "project:")}>关联目标</SecondaryButton>}
        </div>
        <section className="ws-glass-card rounded-xl border p-4">
          {docs ? <Documents project={project} projects={projects} notify={notify} /> : <>
            <div className="flex items-center gap-2">
              <Search size={15} /><input aria-label="筛选任务" placeholder="筛选任务…" value={query} onChange={e => { setQuery(e.target.value); setLimit(40); }}
                className={inputClass} />
              <span className="shrink-0 text-xs text-slate-500">{filtered.length} 项</span>
            </div>
            {!project?.archived && <div className="sticky top-0 z-10 my-3 flex flex-wrap items-center gap-2 rounded-lg bg-slate-50 p-2 text-xs">
              <label className="flex items-center gap-1"><input type="checkbox"
                checked={filtered.some(eligible) && filtered.every(t => !eligible(t) || checked.has(t.id))}
                onChange={e => setIds(e.target.checked ? filtered.filter(eligible).map(t => t.id) : [])} />全选匹配</label>
              <select className={inputClass + " max-w-40"} aria-label="归入项目" value={targetId} onChange={e => setTarget(e.target.value)}>
                {!active.length && <option value="">请先新建项目</option>}
                {active.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
              </select>
              {pending && <label><input type="checkbox" checked={remember} onChange={e => setRemember(e.target.checked)} /> 记住来源</label>}
              <PrimaryButton disabled={busy || !targetId || !selected.length} onClick={() => void run(assign)}>确认归属 ({selected.length})</PrimaryButton>
              {selected.length > 0 && <button onClick={() => setIds([])}>清空</button>}
            </div>}
            {filtered.slice(0, limit).map(t => {

              return <div key={t.id} className="flex items-center gap-3 border-b border-slate-200 py-3 text-sm">
                {!project?.archived && <input type="checkbox" aria-label={t.title} disabled={!eligible(t)} checked={checked.has(t.id)}
                  onChange={e => setIds(e.target.checked ? [...ids, t.id] : ids.filter(x => x !== t.id))} />}
                <button className="min-w-0 flex-1 text-left hover:text-indigo-600" onClick={() => open("tasks", t.id)}>
                  <span className="block truncate font-medium">{t.title}</span>
                  <span className="mt-0.5 block truncate text-xs text-slate-500">{[t.source, t.workDir, t.updatedAt].filter(Boolean).join(" · ")}</span>
                </button>
                {t.goalId && <button className="text-xs text-indigo-600" onClick={() => open("goals", t.goalId ?? undefined)}>所属目标</button>}
                {t.topicId && <span className="text-xs text-slate-500">随话题归属</span>}
                <span className="text-xs text-slate-500">{stateLabel(t)}</span>
                {!project?.archived && !t.goalId && t.status !== "done" && t.status !== "running" && t.blocked !== "cancelled" &&
                  <button className="text-xs text-rose-600" disabled={busy} onClick={() => void run(async () => {
                    if (await confirm({ title: "取消任务", message: "取消「" + t.title + "」并停止自动执行？历史记录将保留。", danger: true })) {
                      await projectsApi.cancel(t.id); setIds(prev => prev.filter(x => x !== t.id));
                    }
                  })}>取消任务</button>}
              </div>;
            })}
            {!filtered.length && <p className="py-8 text-center text-sm text-slate-500">{query ? "没有匹配项" : "暂无任务"}</p>}
            {filtered.length > limit && <SecondaryButton onClick={() => setLimit(v => v + 40)}>加载更多</SecondaryButton>}
          </>}
        </section>
      </div>
    </div>
    {preview && <MigrationPreview {...props} close={() => setPreview(false)} />}
    {creating && <Modal open title="新建项目" width="max-w-lg" onClose={() => { if (!busy) setCreating(false); }}
      footer={<PrimaryButton onClick={() => void run(create)} disabled={!name.trim() || busy}>创建项目</PrimaryButton>}>
      <div className="space-y-4">
        <Field label="项目名称"><input className={inputClass} value={name} onChange={e => setName(e.target.value)} placeholder="例如：Walmart 月度核算" /></Field>
        <Field label="工作目录" hint="可选"><span className="flex items-center gap-2"><input className={inputClass} value={dir} onChange={e => setDir(e.target.value)} />
          <SecondaryButton onClick={() => chooseFolder({ directory: true, multiple: false }).then(p => { if (typeof p === "string") setDir(p); }).catch(e => notify(errText(e), "error"))}><FolderOpen size={16} /></SecondaryButton>
        </span></Field>
        <Field label="默认自治策略" hint="现有权限和预算限制始终生效"><ModePicker value={mode} change={setMode} /></Field>
      </div>
    </Modal>}
    {blockers !== null && <Modal open title={"归档检查 · " + project?.name} onClose={() => setBlockers(null)}
      footer={archiveError || blockers.length ? <SecondaryButton disabled={busy} onClick={() => void run(() => archive(true))}>重新检查</SecondaryButton> :
        <PrimaryButton disabled={busy} onClick={() => void run(() => archive(false))}>确认归档</PrimaryButton>}>
      {archiveError ? <p role="alert" className="mb-3 text-sm text-rose-600">检查未完成 · {archiveError}</p> : <p className="mb-3 text-sm">{blockers.length ? "请先完成、取消或转移以下未完成事项。" : "检查通过。归档后保留历史记录，停止新派发。"}</p>}
      {blockers.map((s, i) => <div key={i} className="flex items-center justify-between gap-3 border-t border-slate-200 py-2 text-sm">
        <span className="min-w-0 break-all">{s}</span>
        {s.startsWith("自动来源 · ") && <SecondaryButton disabled={busy} onClick={() => void run(async () => {
          const source = s.slice("自动来源 · ".length);
          if (await confirm("确认解除来源「" + source + "」的项目绑定？")) {
            await projectsApi.unbind(id, source); await archive(true);
          }
        })}>解除绑定</SecondaryButton>}
      </div>)}
    </Modal>}
  </div>;
}
