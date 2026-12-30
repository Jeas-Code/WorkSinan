import ConditionalDelivery from "../tasks/ConditionalDelivery";
import { useState } from "react";
import { ChevronDown, PackageOpen } from "lucide-react";
import { inputClass, SecondaryButton } from "../../components/ui";
import type { ViewProps } from "./model";
import type { WorkItem } from "../../lib/projects";
import { DeliveryFiles } from "./DeliveryFiles";

function localDay(raw: string | null) {
  if (!raw) return "";
  if (/^\d{4}-\d{2}-\d{2} /.test(raw)) return raw.slice(0, 10);
  const d = new Date(raw);
  if (!Number.isFinite(+d)) return "";
  return [d.getFullYear(), String(d.getMonth() + 1).padStart(2, "0"), String(d.getDate()).padStart(2, "0")].join("-");
}

export default function Deliveries({ projects, employees, overview, open, initial }: ViewProps & { initial?: string }) {
  const [project, setProject] = useState(initial === "today" ? "" : initial ?? "");
  const [day, setDay] = useState(initial === "today" ? localDay(new Date().toISOString()) : "");
  const [person, setPerson] = useState("");
  const [q, setQ] = useState("");
  const [checked, setChecked] = useState(new Set<string>());
  const [batch, setBatch] = useState<WorkItem[]>([]);
  const chosen = overview.items.filter(t => checked.has(t.id) && t.status === "done" && !t.conditional);
  const [limit, setLimit] = useState(40);
  const items = overview.items.filter(t => (t.status === "done" || (t.conditional && t.status==="waiting_review")) && (!project || t.projectId === project) && (!day || localDay(t.completedAt) === day)
    && (!person || t.employeeId === person) && t.title.toLowerCase().includes(q.trim().toLowerCase()))
    .sort((a, b) => (b.completedAt ?? "").localeCompare(a.completedAt ?? ""));
  const ordinary = items.filter(t=>!t.conditional).slice(0,80);
  return <div className="flex h-full flex-col">
    <header className="space-y-4 border-b border-slate-200 bg-white/85 px-6 py-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-xl font-semibold">交付中心 <span className="ml-2 text-sm font-normal text-slate-500">{items.length} 项交付记录</span></h1>
        <div className="flex items-center gap-2">
          <SecondaryButton onClick={() => setChecked(new Set(ordinary.map(t => t.id)))}>选中普通交付前 {ordinary.length} 项</SecondaryButton>
          <SecondaryButton onClick={() => setChecked(new Set())}>清空</SecondaryButton>
          <SecondaryButton disabled={!chosen.length} onClick={() => setBatch(chosen)}>汇总并导出 ({chosen.length}/80)</SecondaryButton>
        </div>
      </div>
      <div className="grid grid-cols-4 gap-3">
        <input className={inputClass} placeholder="搜索任务标题…" value={q} onChange={e => setQ(e.target.value)} />
        <select aria-label="筛选项目" value={project} onChange={e => setProject(e.target.value)} className={inputClass}>
          <option value="">全部项目</option>{projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}</select>
        <select aria-label="筛选员工" value={person} onChange={e => setPerson(e.target.value)} className={inputClass}>
          <option value="">全部员工</option>{employees.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}</select>
        <input type="date" aria-label="交付日期" value={day} onChange={e => setDay(e.target.value)} className={inputClass} />
      </div>
    </header>
    <div className="min-h-0 flex-1 space-y-3 overflow-auto p-6">
      {!items.length && <p className="py-10 text-center text-sm text-slate-500">没有符合条件的交付记录</p>}
      {items.slice(0, limit).map(t => <section key={t.id} className="ws-glass-card flex items-center gap-3 rounded-xl border p-4">
        <input aria-label={t.title} type="checkbox" checked={checked.has(t.id)} disabled={!!t.conditional||(chosen.length >= 80 && !checked.has(t.id))}
          onChange={e => { const next = new Set(checked); if (e.target.checked) next.add(t.id); else next.delete(t.id); setChecked(next); }} />
        <button onClick={() => t.conditional ? open("tasks", t.id) : setBatch([t])} className="flex min-w-0 flex-1 items-center gap-3 text-left">
          <PackageOpen size={18} className="text-emerald-600" />
          <span className="min-w-0 flex-1">
            <b className="block truncate text-sm font-medium">{t.title}</b>
            <span className="mt-1 block truncate text-xs text-slate-500">{[projects.find(p => p.id === t.projectId)?.name ?? "未归属", employees.find(e => e.id === t.employeeId)?.name, t.completedAt ?? "完成时间未知"].filter(Boolean).join(" · ")}</span>
          </span><ChevronDown size={16} />
        </button>
        {!!t.conditional && <ConditionalDelivery id={t.id} waiting={t.status==="waiting_review"} onChanged={()=>setBatch([])}/>}
        <SecondaryButton onClick={() => open("tasks", t.id)}>任务详情</SecondaryButton>
      </section>)}
      {batch.length > 0 && <DeliveryFiles tasks={batch} close={() => setBatch([])} show={id => open("tasks", id)} />}
      {items.length > limit && <SecondaryButton onClick={() => setLimit(n => n + 40)}>加载更多</SecondaryButton>}
    </div>
  </div>;
}
