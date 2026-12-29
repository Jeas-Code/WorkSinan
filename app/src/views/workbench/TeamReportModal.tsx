import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ExternalLink, RefreshCw } from "lucide-react";
import { Modal, SecondaryButton, inputClass } from "../../components/ui";
import type { Project } from "../../lib/projects";
import type { DigitalEmployee } from "../../lib/types";
import { errText } from "../../lib/utils";
import { dayRange, displayCost, duration, reportFilter, snapshotName, type TeamReport } from "./teamReport";

interface Props {
  projects: Project[];
  employees: DigitalEmployee[];
  initialProject: string;
  initialEmployee: string;
  close: () => void;
  openTask: (id: string) => void;
}

export function TeamReportModal({ projects, employees, initialProject, initialEmployee, close, openTask }: Props) {
  const [project, setProject] = useState(initialProject || "all");
  const [employee, setEmployee] = useState(initialEmployee || "all");
  const [range, setRange] = useState(() => dayRange(0));
  const [page, setPage] = useState(0);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const [tick, setTick] = useState(0);
  const [data, setData] = useState<TeamReport>();
  const [tab, setTab] = useState<"people" | "runs">("people");
  const filterError = range.from && range.to && range.from > range.to ? "开始日期不能晚于结束日期" : "";
  useEffect(() => {
    if (filterError) return;
    let active = true;
    setLoading(true);
    setError("");
    const filter = { projectId: reportFilter(project), employeeId: reportFilter(employee), from: range.from, to: range.to, page };
    invoke<TeamReport>("team_report", { filter })
      .then(result => {
        if (!active) return;
        const last = Math.max(0, Math.ceil(result.total.runs / result.pageSize) - 1);
        if (page > last) setPage(last);
        else setData(result);
      })
      .catch(e => { if (active) setError(errText(e)); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [filterError, range, project, employee, page, tick]);
  const total = data?.total;
  const showData = !!data && !!total && !error && !filterError && !loading;
  const inspect = (id: string | null) => {
    setEmployee(id ?? "unknown"); setPage(0); setTab("runs");
  };
  return <Modal open title="历史工作汇报" width="max-w-5xl"
    description="按本机执行开始日期与当时的员工、岗位、项目统计。任务成功退出不代表验收通过。"
    onClose={close}
    footer={<>
      {showData && tab === "runs" && <div className="mr-auto flex items-center gap-3 text-xs">
        <SecondaryButton disabled={!page} onClick={() => setPage(n => n - 1)}>上一页</SecondaryButton>
        第 {page + 1} / {Math.max(1, Math.ceil(total.runs / data.pageSize))} 页
        <SecondaryButton disabled={(page + 1) * data.pageSize >= total.runs} onClick={() => setPage(n => n + 1)}>下一页</SecondaryButton>
      </div>}
      <SecondaryButton disabled={loading && !filterError} onClick={() => setTick(n => n + 1)}><RefreshCw size={13} />刷新</SecondaryButton>
      <SecondaryButton onClick={close}>关闭</SecondaryButton>
    </>}>
    <div className="grid grid-cols-2 gap-2 lg:grid-cols-4">
      <select aria-label="执行时项目" value={project} className={inputClass}
        onChange={e => { setProject(e.target.value); setPage(0); }}>
        <option value="all">全部项目</option><option value="unknown">项目归属未知</option>
        {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
      </select>
      <select aria-label="执行时员工" value={employee} className={inputClass}
        onChange={e => { setEmployee(e.target.value); setPage(0); }}>
        <option value="all">全部员工</option><option value="unknown">员工归属未知</option>
        {employees.map(e => <option key={e.id} value={e.id}>{e.name}</option>)}
        {employee !== "all" && employee !== "unknown" && !employees.some(e => e.id === employee) &&
          <option value={employee}>历史员工 · {employee.slice(0, 8)}</option>}
      </select>
      <input type="date" aria-label="执行开始日期下限" className={inputClass} value={range.from}
        onChange={e => { setRange({ ...range, from: e.target.value }); setPage(0); }} />
      <input type="date" aria-label="执行开始日期上限" className={inputClass} value={range.to}
        onChange={e => { setRange({ ...range, to: e.target.value }); setPage(0); }} />
    </div>
    <div className="mt-3 flex flex-wrap items-center gap-2 text-xs">
      {([["今天", 1], ["近 7 天", 7], ["近 30 天", 30], ["全部日期", 0]] as const).map(([label, n]) =>
        <button key={label} className="rounded-lg border border-slate-200 px-3 py-1.5 hover:bg-slate-100" onClick={() => { setRange(dayRange(n)); setPage(0); }}>{label}</button>)}
      <span className="text-slate-500">各轮费用按对应流水累计，未绑定执行的历史流水单独列示。</span>
    </div>
    {filterError || error ? <p className="mt-4 text-sm text-rose-600" role="alert">{filterError || error}</p> :
      !showData ? <p className="py-12 text-center text-sm text-slate-500">正在汇总执行记录…</p> :
        <>
          <dl className="my-4 grid grid-cols-3 gap-3 rounded-xl bg-slate-50 p-4 lg:grid-cols-6">
            {[["涉及任务", total.tasks.toLocaleString()], ["执行轮次", total.runs.toLocaleString()], ["正常退出", total.normal.toLocaleString()],
            ["累计耗时", duration(total.seconds)], ["已记录 Token", total.usage.tokens.toLocaleString()], ["估算费用", displayCost(total.usage)]].map(([label, value]) =>
              <div key={label} className="min-w-0"><dt className="text-xs text-slate-500">{label}</dt>
                <dd className="mt-1 truncate text-base font-semibold tabular-nums" title={value}>{value}</dd>
              </div>)}
          </dl>
          <p className="text-xs leading-5 text-slate-500">
            {total.failed} 轮异常退出，{total.open} 轮未结束，{total.missingUsage} 轮未匹配流水。耗时仅统计已记录起止时间的轮次。
            每项任务在总计中只算一次，人员分组之间可能存在同一任务。旧数据缺少的归属保持未知。
          </p>
          {!!data.unattributed?.entries && <p className="mt-2 rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-800">
            另有 {data.unattributed.entries} 笔任务流水无法定位轮次，按入账日期统计为 {data.unattributed.tokens.toLocaleString()} Token、{displayCost(data.unattributed)}，未计入上述费用。
          </p>}
          <div className="mt-4 flex gap-3 border-b border-slate-200 text-sm">
            {(["people", "runs"] as const).map(key => <button key={key} aria-pressed={tab === key}
              className={tab === key ? "border-b-2 border-indigo-600 px-3 py-2 font-medium text-indigo-600" : "px-3 py-2"}
              onClick={() => setTab(key)}>{key === "people" ? "员工及岗位快照" : "逐轮明细"}</button>)}
          </div>
          {!total.runs ? <p className="py-8 text-center text-sm text-slate-500">没有匹配的历史执行记录</p> :
            tab === "people" ? <div className="overflow-auto">
              <table className="w-full whitespace-nowrap text-left text-xs">
                <thead className="text-slate-500"><tr>{["执行时员工 / 岗位", "任务", "轮次", "正常退出", "异常退出", "耗时", "Token", "估算费用"].map(title => <th key={title} className="p-2">{title}</th>)}</tr></thead>
                <tbody>{data.employees.map((e, i) => <tr key={i} className="border-t border-slate-200">
                  <td className="max-w-56 p-2">
                    <button onClick={() => inspect(e.employeeId)} className="block max-w-full truncate text-indigo-600 hover:underline"
                      title="查看该员工全部匹配轮次">{snapshotName(e.employee, e.employeeId)}</button>
                    <span className="block truncate text-slate-500" title={e.role || undefined}>{e.role || "岗位未记录"}</span>
                  </td>
                  {[e.counts.tasks, e.counts.runs, e.counts.normal, e.counts.failed, duration(e.counts.seconds),
                  e.counts.usage.entries ? e.counts.usage.tokens.toLocaleString() : "—", displayCost(e.counts.usage)]
                    .map((v, k) => <td key={k} className="p-2 tabular-nums">{v}</td>)}
                </tr>)}</tbody>
              </table>
            </div> : data.rows.map(r => <section key={r.runId} className="flex items-center gap-3 border-b border-slate-200 py-3 text-xs">
              <div className="min-w-0 flex-1">
                <button onClick={() => openTask(r.taskId)} className="flex max-w-full items-center gap-2 text-left font-medium text-indigo-600">
                  <span className="truncate" title={r.taskId}>#{r.runId} · {r.title || r.taskId}</span><ExternalLink size={12} />
                </button>
                <p className="mt-1 truncate text-slate-600">{snapshotName(r.project, r.projectId)} · {snapshotName(r.employee, r.employeeId)} · {r.role || "岗位未记录"} · {r.tool || "工具未记录"}</p>
                <p className="mt-1 text-slate-500">{r.started || "开始时间未知"} → {r.finished || "未结束"} · {duration(r.seconds)}</p>
              </div>
              <div className="shrink-0 text-right tabular-nums">
                <p>{r.exitCode === null ? "未结束" : "退出码 " + r.exitCode}</p>
                <p>{r.usage.entries ? r.usage.tokens.toLocaleString() + " Token · " + displayCost(r.usage) : "无对应流水"}</p>
              </div>
            </section>)}
        </>}
  </Modal>;
}
