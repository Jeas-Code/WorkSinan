import { useEffect, useMemo, useState } from "react";
import { AlertTriangle, ArrowRight } from "lucide-react";
import { Modal, PrimaryButton, SecondaryButton, inputClass } from "../../components/ui";
import { projectsApi, type Grant, type WorkItem } from "../../lib/projects";
import { cn, errText } from "../../lib/utils";
import type { ViewProps } from "./model";
import { compareLines, matchingProjects } from "./planning";

export function Comparison({ id, target, existing }: { id: string; target: string; existing?: Grant }) {
  const [texts, setTexts] = useState<{ source: string; fixed: string | null }>();
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    projectsApi.compare(id, target).then(data => { if (live) setTexts(data); }).catch(e => { if (live) setError(errText(e)); });
    return () => { live = false; };
  }, [id, target]);
  const changes = useMemo(() => texts && texts.fixed !== null ? compareLines(texts.fixed, texts.source) : null, [texts]);
  if (error) return <p className="text-xs text-rose-600">无法读取正文 · {error}</p>;
  if (!texts) return <p className="text-xs text-slate-500">读取正文中…</p>;
  if (!changes) return <details>
    <summary className="cursor-pointer text-xs text-indigo-600">{existing ? "查看当前共享正文" : "预览将要共享的正文"}</summary>
    <pre className="mt-2 max-h-56 overflow-auto whitespace-pre-wrap break-all rounded-lg bg-slate-50 p-3 text-xs">{texts.source.slice(0, 24000)}</pre>
    {texts.source.length > 24000 && <p className="text-xs">仅预览前 24,000 字符，请核对完整原文。</p>}
  </details>;
  if (changes.removed === 0 && changes.added === 0) return <p className="text-xs text-emerald-700">固定版本与当前正文相同。</p>;
  return <details open>
    <summary className="cursor-pointer text-xs font-medium text-indigo-600">版本差异 · 第 {changes.start} 行起，原段落 {changes.removed} 行，现段落 {changes.added} 行</summary>
    <div className="mt-2 grid grid-cols-2 gap-2 text-xs">
      {([["原授权版本", changes.oldText], ["当前正文", changes.newText]]).map(([label, body], i) =>
        <div key={label} className={cn("min-w-0 rounded-lg p-2", i ? "bg-emerald-50 text-emerald-800" : "bg-rose-50 text-rose-800")}>
          <b>{label}</b><pre className="mt-1 max-h-48 overflow-auto whitespace-pre-wrap break-all">{body || "（空）"}</pre>
        </div>)}
    </div>
    {changes.clipped && <p className="mt-2 text-xs text-amber-700">内容过长，差异已截断，请核对完整原文。</p>}
  </details>;
}

export function MigrationPreview({ projects, overview, goals, close, notify, refresh }: ViewProps & { close: () => void }) {
  const active = projects.filter(p => !p.archived);
  const groups = goals.filter(g => !g.projectId);
  const rows = useMemo(() => {
    const identify = matchingProjects(projects, goals);
    return overview.items.filter(t => !t.projectId && t.blocked !== "cancelled")
      .map(t => ({ t, options: identify(t) }));
  }, [overview.items, projects, goals]);
  const [picked, setPicked] = useState<Record<string, string>>({});
  const [limit, setLimit] = useState(50);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState("all");
  const [review, setReview] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const selected = rows.filter(({ t }) => !!picked[t.id]);
  const conflicts = rows.filter(r => r.options.length > 1);
  const filtered = rows.filter(({ t, options }) => {
    if (filter === "conflict" && options.length < 2) return false;
    if (filter === "unique" && options.length !== 1) return false;
    if (filter === "unmatched" && options.length) return false;
    return [t.title, t.workDir, ...t.tags].join(" ").toLowerCase().includes(query.trim().toLowerCase());
  });
  const canMove = (t: WorkItem) => !t.goalId && !t.topicId && t.status !== "running";
  const suggestAll = () => {
    const next = { ...picked };
    for (const { t, options } of filtered) if (canMove(t) && options.length === 1 && !picked[t.id]) next[t.id] = options[0].project.id;
    setPicked(next);
  };
  const submit = async () => {
    if (busy) return;
    const batches = new Map<string, string[]>();
    for (const { t } of selected) {
      const id = picked[t.id];
      const group = batches.get(id) ?? [];
      group.push(t.id);
      batches.set(id, group);
    }
    setBusy(true); setError("");
    let moved = 0;
    try {
      for (const [id, ids] of batches) {
        await projectsApi.assign(ids, id, false);
        moved += ids.length;
      }
      notify("已确认归属 " + moved + " 项，其他工作仍保留原状", "success");
      close();
    } catch (e) { setError("已处理 " + moved + " 项。其余未完成，请核对后重试。" + errText(e)); setReview(false); }
    finally { refresh(); setBusy(false); }
  };
  return <Modal open title={review ? "确认归属清单" : "历史工作归类"} width="max-w-4xl" onClose={() => { if (!busy) close(); }}
    description="只调整选中任务的项目关联。目标、群话题和运行中任务须在原入口处理。自动规则在「待确认来源」单独配置。"
    footer={<>
      <span className="mr-auto text-xs text-slate-500">已选 {selected.length} / {rows.length} 项</span>
      <SecondaryButton disabled={busy} onClick={() => { if (review) setReview(false); else close(); }}>{review ? "返回调整" : "取消"}</SecondaryButton>
      <PrimaryButton disabled={!selected.length || busy} onClick={() => { if (review) void submit(); else { setReview(true); setLimit(50); } }}>
        {busy ? "处理中…" : review ? "确认归类" : "预览变更"}<ArrowRight size={14} />
      </PrimaryButton></>}>
    {error && <p role="alert" className="mb-3 break-all text-sm text-rose-600">{error}</p>}
    {!review && <div className="space-y-3">
      <p className="flex items-center gap-2 text-xs text-amber-700"><AlertTriangle size={15} />{conflicts.length} 项多重匹配保留人工选择，另有 {groups.length} 个未归属目标。</p>
      <div className="flex gap-2">
        <input aria-label="筛选历史工作" value={query} onChange={e => { setQuery(e.target.value); setLimit(50); }} placeholder="标题、标签或目录…" className={inputClass} />
        <select aria-label="建议类型" value={filter} onChange={e => { setFilter(e.target.value); setLimit(50); }} className={inputClass + " max-w-40"}>
          <option value="all">全部任务</option><option value="unique">唯一匹配</option><option value="conflict">多重匹配</option><option value="unmatched">无匹配</option>
        </select>
        <SecondaryButton className="shrink-0" onClick={suggestAll}>选中唯一匹配</SecondaryButton>
        <SecondaryButton className="shrink-0" onClick={() => setPicked({})}>清空</SecondaryButton>
      </div>
    </div>}
    {(review ? selected : filtered).slice(0, limit).map(({ t, options }) =>
      <div key={t.id} className="flex items-center gap-3 border-b border-slate-200 py-3 text-xs">
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-medium" title={t.title}>{t.title}</p>
          <p className="truncate text-slate-500" title={t.workDir ?? ""}>{t.workDir} {t.tags.join(" · ")}</p>
          <p className={cn("break-all", options.length > 1 ? "text-amber-700" : "text-slate-500")}>
            {options.map(m => m.project.name + "（" + m.reasons.join("、") + "）").join("、") || "无明确匹配"}
          </p>
        </div>
        {!canMove(t) ? <span className="text-amber-700">{t.goalId ? "关联目标" : t.topicId ? "关联话题" : "执行中"}</span> :
          review ? <b className="max-w-48 truncate">{active.find(p => p.id === picked[t.id])?.name ?? "项目已变化"}</b> :
            <select aria-label={t.title} className={inputClass + " max-w-48"} value={picked[t.id] ?? ""}
              onChange={e => setPicked({ ...picked, [t.id]: e.target.value })}>
              <option value="">保留未归属</option>{active.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>}
      </div>)}
    {!filtered.length && !review && <p className="py-8 text-center text-sm text-slate-500">暂无匹配的未归属任务</p>}
    {(review ? selected : filtered).length > limit && <SecondaryButton onClick={() => setLimit(n => n + 50)}>加载更多</SecondaryButton>}
  </Modal>;
}
