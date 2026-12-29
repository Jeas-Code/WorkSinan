import { useEffect, useMemo, useRef, useState } from "react";
import { Bell, ChevronRight, Clock3, Search } from "lucide-react";
import { projectsApi, type ProjectDocument } from "../../lib/projects";
import { api } from "../../lib/api";
import { Modal, SecondaryButton, inputClass } from "../../components/ui";
import type { ChatGroup, DocumentHit } from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import { loadSetting, saveSetting, stateLabel, summarize, type Open, type WorkspaceData } from "./model";
import { matchingSections } from "./settings";

interface Entry {
  label: string;
  hint: string;
  key: string;
  run: () => void;
}

export function CommandMenu({ data, open, close, commands, projectId }: {
  projectId?: string;
  data?: WorkspaceData;
  open: Open;
  close: () => void;
  commands: Array<{ key: string; label: string; run: () => void }>;
}) {
  const [raw, setRaw] = useState("");
  const query = raw.trim().toLocaleLowerCase();
  const [selected, setSelected] = useState(0);
  const [scope, setScope] = useState(projectId ?? "");
  const [docs, setDocs] = useState<Array<ProjectDocument|DocumentHit>>([]);
  const [groups, setGroups] = useState<ChatGroup[]>([]);
  const [error, setError] = useState("");
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let live = true;
    api.listChatGroups().then(rows => { if (live) setGroups(rows); }).catch(e => { if (live) setError(errText(e)); });
    return () => { live = false; };
  }, []);
  useEffect(() => {
    if (!query) return;
    let live = true;
    const timer = window.setTimeout(() => {
      const find=scope?projectsApi.documents().then(all=>all.filter(d=>d.projectId===scope&&d.title.toLocaleLowerCase().includes(query))):api.searchDocuments(query);
      void find.then(rows => { if (live) setDocs(rows); })
        .catch(e => { if (live) setError("文档检索失败 · " + errText(e)); });
    }, 230);
    return () => { live = false; window.clearTimeout(timer); };
  }, [query,scope]);
  const results = useMemo(() => {
    const rows: Entry[] = [];
    const matches = (name: string) => name.toLocaleLowerCase().includes(query);
    const add = (key: string, label: string, hint: string, run: () => void) => rows.push({ key: hint + ":" + key, label, hint, run });
    for (const c of commands) if (matches(c.label)) add(c.key, c.label, "操作", () => { close(); c.run(); });
    if (!query) return rows;
    for (const s of matchingSections(query)) add(s.id, s.label, "设置", () => open("settings", s.id));
    for (const p of data?.projects ?? []) if ((!scope||p.id===scope)&&matches(p.name)) add(p.id, p.name, "项目", () => open("projects", p.id));
    for (const g of data?.goals ?? []) if ((!scope||g.projectId===scope)&&matches(g.title)) add(g.id, g.title, "目标", () => open("goals", g.id));
    if(!scope)for (const e of data?.employees ?? []) if (matches([e.name, e.handle, e.role].join(" "))) add(e.id, e.name + " · " + e.role, "员工", () => open("employees", e.id));
    if(!scope)for (const g of groups) if (matches(g.name)) add(g.id, g.name, "群聊", () => open("chat", g.id));
    for (const d of docs) add(d.id, d.title, "docType" in d ? (d.docType === "meeting" ? "会议" : "知识"):"项目资料", () => {
      api.openDocument(d.relPath).then(close).catch(e => setError(errText(e)));
    });
    for (const t of data?.overview.items ?? []) {
      if(scope&&t.projectId!==scope)continue;
      if (matches(t.title) || matches(t.id)) add(t.id, t.title, "任务 · " + stateLabel(t), () => open("tasks", t.id));
      if (rows.length >= 100) break;
    }
    return rows;
  }, [query, commands, data, docs, groups, close, open, scope]);
  useEffect(() => {
    list.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  return <Modal open title="全局搜索" description="搜索当前工作区 · ↑ ↓ 选择，回车打开，Esc 关闭" onClose={close} width="max-w-xl">
    <div className="relative">
      <Search size={17} className="absolute left-3 top-2.5 text-slate-400" />
      <input value={raw} placeholder="搜索任务、资料、群组、项目或设置…" aria-label="全局搜索"
        role="combobox" aria-expanded="true" aria-controls="ws-results" aria-activedescendant={results[selected] ? "ws-result-" + selected : undefined}
        className={inputClass + " pl-10"} onChange={e => { setRaw(e.target.value); setSelected(0); setDocs([]); setError(""); }}
        onKeyDown={e => {
          if (e.nativeEvent.isComposing || !results.length) return;
          if (e.key === "Enter") { e.preventDefault(); results[selected]?.run(); }
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault(); setSelected(i => (i + (e.key === "ArrowDown" ? 1 : -1) + results.length) % results.length);
          }
        }} />
    </div>
    <select className={inputClass+" mt-2"} value={scope} aria-label="查找范围" onChange={e=>{setScope(e.target.value);setDocs([]);setSelected(0);setError("");}}>
      <option value="">全部工作区内容</option>
      {data?.projects.map(p=><option key={p.id} value={p.id}>{p.name} · 任务、目标和自有资料标题</option>)}
    </select>
    {error && <p className="mt-2 text-xs text-rose-600">{error}</p>}
    <div ref={list} id="ws-results" role="listbox" aria-label="匹配结果" className="mt-3 max-h-[44vh] space-y-1 overflow-auto">
      {results.map((row, i) => <button role="option" aria-selected={i === selected} id={"ws-result-" + i}
        key={row.key} onClick={row.run}
        className={cn("flex w-full items-center gap-3 rounded-lg px-3 py-2 text-left text-sm hover:bg-slate-100", i === selected && "bg-indigo-50 text-indigo-700")}>
        <span className="shrink-0 text-xs text-slate-500">{row.hint}</span><span className="flex-1 truncate">{row.label}</span><ChevronRight size={13} />
      </button>)}
      {!results.length && <p className="p-5 text-center text-sm text-slate-500">没有匹配项，尝试更短的关键词</p>}
    </div>
    {results.length >= 100 && <p className="mt-2 text-xs text-slate-500">仅显示部分结果，请缩小搜索范围。</p>}
  </Modal>;
}

interface Notice { key: string; label: string; hint: string; run: () => void }
type NoticeFlags = Record<string, { read?: boolean; later?: number }>;

function notices(data: WorkspaceData, open: Open) {
  const rows: Notice[] = [];
  const { approvals, pending, review, decisions } = summarize(data);
  const { conflicts } = data.overview;
  if (conflicts) rows.push({ key: "conflict:" + conflicts, label: "待裁决的事实冲突", hint: conflicts + " 项", run: () => open("review") });
  for (const g of approvals) rows.push({ key: "goal:" + g.id + g.updatedAt, label: g.title, hint: "目标审批", run: () => open("goals", g.id) });
  for (const d of decisions) rows.push({ key: "decision:" + d.id, label: d.reason, hint: "待决策", run: () => open("goals", d.goalId) });
  for (const t of [...pending, ...review, ...data.overview.items.filter(t => t.status === "failed" && t.blocked !== "cancelled" && !pending.includes(t))]) {
    rows.push({
      key: t.id + ":" + t.status + ":" + t.updatedAt, label: t.title, hint: stateLabel(t),
      run: () => t.blocked === "pending_project" ? open("projects", "pending") : open("tasks", t.id)
    });
  }
  return rows;
}

export function Notifications({ root, data, open, close }: { root: string; data: WorkspaceData; open: Open; close: () => void }) {
  const storage = "worksinan.notifications." + root;
  const [flags, setFlags] = useState<NoticeFlags>(() => {
    try { return JSON.parse(loadSetting(storage) ?? "{}") ?? {}; } catch { return {}; }
  });
  const [limit, setLimit] = useState(30);
  const [saved, setSaved] = useState(true);
  const [showLater, setShowLater] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 30000); return () => window.clearInterval(timer); }, []);
  const rows = notices(data, open);
  const edit = (key: string, patch: NoticeFlags[string]) => {
    const fresh: NoticeFlags = {};
    for (const row of rows) if (flags[row.key]) fresh[row.key] = flags[row.key];
    fresh[key] = { ...fresh[key], ...patch };
    setFlags(fresh); setSaved(saveSetting(storage, JSON.stringify(fresh)));
  };
  const visible = rows.filter(n => showLater || !((flags[n.key]?.later ?? 0) > now));
  return <Modal open title="通知中心" description="标记已读和稍后提醒只影响通知展示，未处理事项仍在工作台保留。" onClose={close}>
    <label className="mb-2 flex items-center gap-2 text-xs"><input type="checkbox" checked={showLater} onChange={e => setShowLater(e.target.checked)} />显示稍后提醒的事项</label>
    {!saved && <p className="text-xs text-rose-600">通知偏好未能保存。</p>}
    {!visible.length && <p className="my-6 text-center text-sm text-slate-500">暂无待显示通知</p>}
    {visible.slice(0, limit).map(n => {
      const flag = flags[n.key];
      const later = (flag?.later ?? 0) > now;
      return <div key={n.key} className="flex items-center gap-2 border-b border-slate-200 py-3">
        <Bell size={15} className={flag?.read ? "text-slate-400" : "text-indigo-600"} />
        <button className="min-w-0 flex-1 text-left" onClick={() => { edit(n.key, { read: true }); n.run(); }}>
          <span className="block truncate text-sm">{n.label}</span><span className="text-xs text-slate-500">{n.hint}</span></button>
        <SecondaryButton onClick={() => edit(n.key, { read: !flag?.read })}>{flag?.read ? "标为未读" : "标为已读"}</SecondaryButton>
        <SecondaryButton onClick={() => edit(n.key, { later: later ? 0 : Date.now() + 3600000 })}><Clock3 size={13} />{later ? "取消稍后" : "一小时后"}</SecondaryButton>
      </div>;
    })}
    {visible.length > limit && <SecondaryButton onClick={() => setLimit(n => n + 30)}>加载更多</SecondaryButton>}
  </Modal>;
}
