import { useState } from "react";
import { api } from "../../lib/api";
import type { DigitalEmployee, GoalBoardDetail, ObjectiveRule, ToastTone } from "../../lib/types";
import { errText } from "../../lib/utils";

const names = { delivery: "成果交付", metric: "业务指标", operation: "每日运营" };
const states = { missing: "缺少有效证据", met: "证据达标，待终验", operating: "持续运营中", observing: "观察期内", missed: "指标未达标" };
const field = "w-full min-w-0 rounded-lg border border-slate-200 bg-white px-2 py-1.5 text-xs";
const action = "rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white disabled:opacity-50";
export function GoalOversightPanel({ detail, employees, refresh, notify }: {
  detail: GoalBoardDetail;
  employees: DigitalEmployee[];
  refresh: () => Promise<void>;
  notify: (text: string, tone?: ToastTone) => void;
}) {
  const { goal, milestones, oversight: data } = detail;
  const [kind, setKind] = useState<ObjectiveRule["kind"]>("delivery");
  const [busy, setBusy] = useState(false);
  const now = new Date();
  const today = new Date(now.getTime() - now.getTimezoneOffset() * 60000).toISOString().slice(0, 10);
  if (!data) return null;
  const editable = goal.status === "active" && ["planning", "awaiting_approval"].includes(goal.planningPhase ?? "");
  const submit = async (fn: () => Promise<unknown>, form: HTMLFormElement) => {
    setBusy(true);
    try {
      await fn();
      form.reset();
      await refresh();
    } catch (err) {
      notify(errText(err), "error");
    } finally {
      setBusy(false);
    }
  };
  return <section className="space-y-2 rounded-xl border border-slate-200 bg-white p-3 text-xs text-slate-700">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h4 className="font-semibold">执行授权与验收</h4>
      <span className="text-slate-500">{data.version ? "已批准版本 " + data.version : "未记录授权版本"} · {data.decisions.length} 项待决定</span>
    </div>
    {data.decisions.map(d => <form key={d.id} className="space-y-2 rounded-lg bg-amber-50 p-2" onSubmit={event => {
      event.preventDefault();
      const form = event.currentTarget;
      const answer = String(new FormData(form).get("answer") ?? "").trim();
      void submit(() => api.resolveGoalDecision(goal.id, d.id, answer), form);
    }}>
      <p className="whitespace-pre-wrap break-words">{d.reason}</p>
      <div className="flex gap-2">
        <input name="answer" aria-label="决策回复" required className={field} placeholder="回复负责人。扩大授权需重新审批计划" />
        <button className={action + " shrink-0"} disabled={busy}>回复</button>
      </div>
    </form>)}
    {data.assessments.map(a => <details key={a.id} className="rounded-lg bg-slate-50 p-2">
      <summary className="cursor-pointer break-words">
        {names[a.rule.kind]} · {a.rule.title} · {states[a.status]} · 有效 {a.verified}/{a.expected} · 逾期补交 {a.late}
      </summary>
      <div className="mt-2 space-y-1 break-all">
        <p>{a.rule.startDay} 至 {a.rule.endDay ?? "持续"} · {a.rule.filename}</p>
        {a.rule.kind === "metric" && <p>目标下限 {a.rule.target} {a.rule.unit} · 期末值 {a.actual ?? "待核实"}</p>}
        <p>验收项 ID {a.id}</p>
        {a.files.map(f => <p key={f.path}>{f.period ?? f.day} {f.current ? "已核对" : "版本失效"} · {f.path}</p>)}
      </div>
    </details>)}
    {editable && milestones.length > 0 && <details>
      <summary className="cursor-pointer font-medium text-indigo-700">添加验收项</summary>
      <form className="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-2" onSubmit={event => {
        event.preventDefault();
        const form = event.currentTarget;
        const values = new FormData(form);
        const value = (k: string) => String(values.get(k) ?? "").trim();
        const rule: ObjectiveRule = { kind, title: value("title"), milestoneId: value("milestoneId"),
          filename: value("filename"), startDay: value("startDay"), endDay: value("endDay") || null,
          target: kind === "metric" ? Number(value("target")) : null, unit: value("unit") || null };
        void submit(() => api.configureGoalObjective(goal.id, rule), form);
      }}>
        <label>类型<select className={field} value={kind} onChange={e => setKind(e.target.value as ObjectiveRule["kind"])}>
          {Object.entries(names).map(([k,v]) => <option value={k} key={k}>{v}</option>)}
        </select></label>
        <label>关联阶段<select className={field} name="milestoneId" required>
          {milestones.map(m => <option key={m.id} value={m.id}>{m.title}</option>)}
        </select></label>
        <label>验收要求<input className={field} name="title" required placeholder="范围、来源、口径" /></label>
        <label>产物文件名<input className={field} name="filename" required placeholder={kind === "metric" ? "metric.json" : "方案.md"}/></label>
        <label>开始日<input className={field} type="date" name="startDay" required defaultValue={today}/></label>
        <label>结束日{kind === "operation" && "（留空持续运营）"}<input className={field} type="date" name="endDay" required={kind === "metric"}/></label>
        {kind === "metric" && <>
          <label>目标下限<input type="number" step="any" name="target" className={field} required/></label>
          <label>单位<input name="unit" className={field} required/></label>
          <p className="sm:col-span-2">期末 JSON 的分子除以分母，需注明业务日、单位、来源和样本完整性。</p>
        </>}
        <button className={action + " justify-self-start"} disabled={busy}>保存验收项</button>
      </form>
    </details>}
    {data.assignments.length > 0 && <details>
      <summary className="cursor-pointer">最近岗位分配</summary>
      {data.assignments.map((a,i) => <p key={i} className="mt-1 break-words">{a.at} · {employees.find(e => e.id === a.employeeId)?.name ?? a.employeeId} · {detail.tasks.find(t => t.id === a.taskId)?.title ?? a.taskId} · {a.reason}</p>)}
    </details>}
  </section>;
}
