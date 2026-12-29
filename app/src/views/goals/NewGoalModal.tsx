import { assignStages, type Pick } from "./assignStages";
import { useEffect, useState } from "react";
import { Field, inputClass, Modal, PrimaryButton, SecondaryButton } from "../../components/ui";
import { api } from "../../lib/api";
import { useSavedDraft } from "../../lib/useSavedDraft";
import { projectsApi, type Project } from "../../lib/projects";
import type { ChatGroup, DigitalEmployee, Goal, GoalSuggestion } from "../../lib/types";
import { errText } from "../../lib/utils";

const count = (n: number) => n.toLocaleString("zh-CN");

export function BudgetEstimate({ plan }: { plan: GoalSuggestion }) {
  return (
    <div className="min-w-0 space-y-1.5 text-xs leading-5 text-slate-600">
      <div className="flex flex-wrap items-baseline gap-x-2 text-indigo-800">
        <span className="font-medium">建议总预算</span>
        <strong className="text-lg tabular-nums">{count(plan.totalTokenBudget)}</strong> Token
      </div>
      <p>{plan.signals.join(" · ")}</p>
      <p>预计 {plan.calls} 次调用 × 每次 {count(plan.tokensPerCall)} Token，预留 20%，向上取整到万。</p>
      <p className="text-[11px] text-slate-500">
        {plan.samples < 3 ? "本机用量样本不足 3 条，采用默认估值。" : `参考本机最近 ${plan.samples} 笔长期目标用量的中位数（取值范围 2 万至 200 万）。`}
        计入工具上报的缓存输入，实际用量可能不同。
      </p>
    </div>
  );
}

type Props = {
  groups: ChatGroup[];
  employees: DigitalEmployee[];
  fixedGroup?: string;
  fixedProject?: string;
  onClose: () => void;
  onCreated: (goal: Goal) => void;
};

export default function NewGoalModal({ groups, employees, fixedGroup, fixedProject, onClose, onCreated }: Props) {
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [successCriteria, setCriteria] = useState("");
  const [groupId, setGroup] = useState(fixedGroup ?? "");
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectId, setProjectId] = useState(fixedProject ?? "");
  const [customBudget, setBudget] = useState<number>();
  const [lead, setLead] = useState("");
  const [picks, setPicks] = useState<Record<string, Pick>>({});
  const [scheduleKind, setKind] = useState("daily");
  const [scheduleValue, setSchedule] = useState("09:30");
  const [maxHops, setHops] = useState(3);
  const [stall, setStall] = useState(120);
  const [currentState, setState] = useState("");
  const [paused, setPaused] = useState(false);
  const [result, setResult] = useState<{ key: string; plan?: GoalSuggestion; error?: string }>();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const saved = useSavedDraft({
    kind: "goal", scope: JSON.stringify([fixedProject, fixedGroup]), title: title.trim() || "新建长期目标",
    value: { title, description, successCriteria, groupId, projectId, customBudget, lead, picks,
      scheduleKind, scheduleValue, maxHops, stall, currentState, paused },
    empty: !title && !description && !successCriteria && !currentState && !projectId && !customBudget &&
      !lead && !paused && groupId === (fixedGroup ?? "") && !Object.keys(picks).length &&
      scheduleKind === "daily" && scheduleValue === "09:30" && maxHops === 3 && stall === 120,
    restore: data => {
      setTitle(data.title);
      setDescription(data.description);
      setCriteria(data.successCriteria);
      setGroup(fixedGroup ?? data.groupId);
      setProjectId(fixedProject ?? data.projectId);
      setBudget(data.customBudget);
      setLead(data.lead);
      setPicks(data.picks);
      setKind(data.scheduleKind);
      setSchedule(data.scheduleValue);
      setHops(data.maxHops);
      setStall(data.stall);
      setState(data.currentState);
      setPaused(data.paused);
    },
  });
  useEffect(() => {
    let live = true;
    void projectsApi.list().then(items => { if (live) setProjects(items.filter(p => !p.archived)); })
      .catch(e => { if (live) setError(errText(e)); });
    return () => { live = false; };
  }, []);
  const key = JSON.stringify([title, description, successCriteria, groupId]);
  useEffect(() => {
    if (!title.trim()) return;
    let live = true;
    const timer = window.setTimeout(() => {
      api.suggestGoalPlan({ title, description, successCriteria, groupId, ownerEmployeeId: "" })
        .then((plan) => { if (live) setResult({ key, plan }); })
        .catch((e) => { if (live) setResult({ key, error: errText(e) }); });
    }, 260);
    return () => { live = false; window.clearTimeout(timer); };
  }, [title, description, successCriteria, groupId, key]);

  const plan = result?.key === key ? result.plan : undefined;
  const group = groups.find((g) => g.id === plan?.groupId);
  const eligible = employees.filter((e) => plan?.eligible.includes(e.id));
  const owner = plan?.eligible.includes(lead) ? lead : plan?.ownerEmployeeId;
  const budget = customBudget ?? plan?.totalTokenBudget ?? 0;
  const stages = plan ? assignStages(plan, owner, picks) : [];
  const updatePick = (role: string, change: Pick) =>
    setPicks((prev) => ({ ...prev, [role]: { ...prev[role], ...change } }));
  const validSchedule = Number.isInteger(maxHops) && maxHops >= 1 && maxHops <= 8
    && Number.isInteger(stall) && (stall === 0 || (stall >= 5 && stall <= 1440));
  const validBudget = Number.isSafeInteger(budget) && budget > 0;
  const ready = group && owner && validBudget && validSchedule && stages.length > 0;
  async function save() {
    if (!ready || !group || !owner || saving) return;
    const project = projects.find(p => p.id === projectId);
    if (projectId && !project) { setError("该项目不可用或已归档，请重新选择。"); return; }
    const finish = saved.submission();
    setSaving(true);
    setError("");
    try {
      const goal = await api.createGoal({
        title: title.trim(), description: description.trim(), successCriteria: successCriteria.trim(),
        groupId: group.id, ownerEmployeeId: owner, projectId: projectId || null,
        workDir: project?.workDir ?? group.defaultWorkDir,
        totalTokenBudget: budget, status: paused ? "paused" : "active", planningPhase: "awaiting_approval",
        scheduleKind, scheduleValue, maxHops, stallTimeoutMinutes: stall, currentState,
      }, stages);
      finish();
      onCreated(goal);
    } catch (e) { setError(errText(e)); setSaving(false); }
  }

  return (
    <Modal open title="新建长期目标" width="max-w-3xl" onClose={() => { if (!saving) onClose(); }}
      description="输入目标后，本机会估算全程用量并匹配岗位。草案经你批准后才会派工。"
      footer={<>
        <span className="mr-auto text-xs text-slate-500" role="status">{error || (!validSchedule && "请核对接力跳数和停滞告警") || (plan && !validBudget && "请填写正整数预算") || (plan ? `共 ${stages.length} 个阶段 · 总预算 ${count(budget)} Token` : "")}</span>
        <SecondaryButton onClick={onClose} disabled={saving}>取消</SecondaryButton>
        <PrimaryButton onClick={() => void save()} disabled={!ready || saving}>{saving ? "保存中…" : "创建待审批计划"}</PrimaryButton>
      </>}>
      <fieldset className="min-w-0 space-y-4" disabled={saving}>
        {saved.status && <p className="text-xs text-slate-500" role="status">{saved.status}</p>}
        <Field label="所属项目">
          <select className={inputClass} value={projectId} disabled={!!fixedProject} onChange={e => setProjectId(e.target.value)}>
            <option value="">未归属</option>
            {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
        </Field>
        <Field label="目标标题">
          <input value={title} onChange={e => setTitle(e.target.value)} placeholder="例如，写一份公司财税业务咨询指南" className={inputClass} />
        </Field>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="目标说明与工作量">
            <textarea className={inputClass} rows={2} placeholder="交付几份、面向谁、要查哪些资料" value={description} onChange={e => setDescription(e.target.value)} />
          </Field>
          <Field label="验收标准">
            <textarea className={inputClass} rows={2} placeholder="例如，提供 2 个案例及可核查的政策来源" value={successCriteria} onChange={e => setCriteria(e.target.value)} />
          </Field>
          <Field label="协作群组">
            <select className={inputClass} disabled={!!fixedGroup} value={groupId}
              onChange={e => { setGroup(e.target.value); setLead(""); setPicks({}); }}>
              <option value="">自动匹配{group ? ` · ${group.name}` : ""}</option>
              {groups.map(g => <option key={g.id} value={g.id}>{g.name}</option>)}
            </select>
          </Field>
          <Field label="目标负责人" hint="按岗位、技能和负荷推荐">
            <select className={inputClass} value={owner ?? ""} onChange={e => setLead(e.target.value)} disabled={!plan}>
              {!plan && <option value="">等待匹配</option>}
              {eligible.map(e => <option key={e.id} value={e.id}>{e.name} · {e.role}</option>)}
            </select>
          </Field>
        </div>
        {!plan ? <p role="status" className="rounded-lg bg-slate-50 p-4 text-sm text-slate-600">
          {!title.trim() ? "填写标题后查看建议。数量、工作范围和验收要求会影响估算。" : result?.key === key ? result.error : "正在估算用量并匹配岗位…"}
        </p> : <>
          <section className="grid gap-4 rounded-xl border border-indigo-100 bg-indigo-50/60 p-4 sm:grid-cols-[1fr_13rem]">
            <BudgetEstimate plan={plan} />
            <div className="space-y-1">
              <Field label="目标总预算（Token）">
                <input type="number" min={1} className={inputClass} value={budget || ""} onChange={e => setBudget(Number(e.target.value))} />
              </Field>
              <button className="text-xs text-indigo-700 underline" onClick={() => setBudget(undefined)}>采用建议值</button>
              <p className="text-[11px] leading-5 text-slate-500">跨日累计，用尽后暂停新调用。在途调用结算时可能超出预算。</p>
            </div>
          </section>
          <section className="space-y-2">
            <h4 className="text-sm font-semibold text-slate-800">阶段分工</h4>
            <p className="break-all text-xs text-slate-500">{group?.name} · {group?.defaultWorkDir || "使用工作台默认目录"}</p>
            {stages.map((m,i) => {
              const role = m.title.split(" · ")[0];
              return <div key={role} className="grid items-center gap-2 rounded-lg border border-slate-200 p-3 sm:grid-cols-[1fr_9rem_9rem]">
                <div>
                  <div className="text-xs font-semibold text-slate-800">{i+1}. {role}</div>
                  <p className="mt-1 whitespace-pre-wrap break-words text-xs leading-5 text-slate-500">{m.acceptanceCriteria}</p>
                </div>
                <Field label="执行人">
                  <select className={inputClass} value={m.ownerEmployeeId ?? ""} onChange={e => updatePick(role, { owner:e.target.value })}>
                    {eligible.map(e => <option key={e.id} value={e.id}>{e.name}</option>)}
                  </select>
                </Field>
                <Field label="独立复核">
                  <select className={inputClass} value={m.reviewerEmployeeId ?? ""} onChange={e => updatePick(role, { reviewer:e.target.value })}>
                    {!m.reviewerEmployeeId && <option value="">缺少审核岗</option>}
                    {eligible.filter(e => plan.reviewers.includes(e.id) && e.id !== m.ownerEmployeeId).map(e => <option key={e.id} value={e.id}>{e.name}</option>)}
                  </select>
                </Field>
              </div>;
            })}
            {stages.some(m => !m.reviewerEmployeeId) && <p role="alert" className="text-xs text-amber-700">可以保存草案。请在审批前为缺岗阶段补齐不同于执行人的合格复核人。</p>}
          </section>
        </>}
        <details>
          <summary className="cursor-pointer text-xs font-medium text-slate-600">巡检时间、接力限制与初始进展</summary>
          <div className="mt-3 grid gap-3 sm:grid-cols-2">
            <Field label="巡检周期">
              <select className={inputClass} value={scheduleKind} onChange={e => {
                const v=e.target.value;
                setKind(v); setSchedule(v === "daily" ? "09:30" : v === "weekly" ? "1 09:30" : "240");
              }}>
                <option value="daily">每日</option><option value="weekly">每周</option><option value="interval">固定间隔</option>
              </select>
            </Field>
            <Field label={scheduleKind === "interval" ? "间隔（分钟）" : "巡检时间"}>
              <input className={inputClass} value={scheduleValue} onChange={e => setSchedule(e.target.value)} />
            </Field>
            <Field label="单轮最大接力跳数（1–8）"><input className={inputClass} type="number" min={1} max={8} value={maxHops} onChange={e=>setHops(Number(e.target.value))} /></Field>
            <Field label="停滞告警（5–1440 分钟，0 关闭）"><input className={inputClass} type="number" min={0} max={1440} value={stall} onChange={e=>setStall(Number(e.target.value))} /></Field>
            <Field label="初始进展"><textarea className={inputClass} value={currentState} onChange={e=>setState(e.target.value)} /></Field>
            <label className="text-xs text-slate-600"><input type="checkbox" checked={paused} onChange={e => setPaused(e.target.checked)} /> 创建后暂停巡检</label>
          </div>
        </details>
      </fieldset>
    </Modal>
  );
}
