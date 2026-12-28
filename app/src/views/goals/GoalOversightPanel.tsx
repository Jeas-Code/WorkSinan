import { useState } from "react";
import { api } from "../../lib/api";
import type { DigitalEmployee, GoalBoardDetail, ObjectiveRule, ToastTone } from "../../lib/types";
import { errText } from "../../lib/utils";

const names = { delivery: "成果交付", metric: "业务指标", operation: "每日运营" };
const states = { missing: "缺少有效证据", met: "证据达标，待终验", operating: "持续运营中", observing: "观察期内", missed: "指标未达标" };
const field = "w-full min-w-0 rounded-lg border border-slate-200 bg-white px-2 py-1.5 text-xs";
const action = "rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white disabled:opacity-50";
const subtleBtn = "rounded-lg border border-slate-200 bg-white px-2.5 py-1 text-xs font-medium text-slate-600 hover:bg-slate-50 disabled:opacity-50";
const dangerBtn = "rounded-lg border border-rose-200 bg-rose-50 px-2.5 py-1 text-xs font-medium text-rose-700 hover:bg-rose-100 disabled:opacity-50";

function ObjectiveRuleFields({
  kind,
  onKindChange,
  milestones,
  defaultRule,
  today,
  lockIdentity,
}: {
  kind: ObjectiveRule["kind"];
  onKindChange: (next: ObjectiveRule["kind"]) => void;
  milestones: GoalBoardDetail["milestones"];
  defaultRule?: ObjectiveRule;
  today: string;
  lockIdentity?: boolean;
}) {
  return (
    <>
      <label>
        类型
        <select
          className={field}
          value={kind}
          disabled={lockIdentity}
          onChange={(e) => onKindChange(e.target.value as ObjectiveRule["kind"])}
        >
          {Object.entries(names).map(([k, v]) => (
            <option value={k} key={k}>
              {v}
            </option>
          ))}
        </select>
      </label>
      <label>
        关联阶段
        <select
          className={field}
          name="milestoneId"
          required
          disabled={lockIdentity}
          defaultValue={defaultRule?.milestoneId ?? milestones[0]?.id ?? ""}
        >
          {milestones.map((m) => (
            <option key={m.id} value={m.id}>
              {m.title}
            </option>
          ))}
        </select>
      </label>
      <label>
        验收要求
        <input
          className={field}
          name="title"
          required
          defaultValue={defaultRule?.title ?? ""}
          placeholder="范围、来源、口径"
        />
      </label>
      <label>
        产物文件名
        <input
          className={field}
          name="filename"
          required
          readOnly={lockIdentity}
          defaultValue={defaultRule?.filename ?? ""}
          placeholder={kind === "metric" ? "metric.json" : "方案.md"}
        />
      </label>
      <label>
        开始日
        <input
          className={field}
          type="date"
          name="startDay"
          required
          defaultValue={defaultRule?.startDay ?? today}
        />
      </label>
      <label>
        结束日{kind === "operation" && "（留空持续运营）"}
        <input
          className={field}
          type="date"
          name="endDay"
          required={kind === "metric"}
          defaultValue={defaultRule?.endDay ?? ""}
        />
      </label>
      {kind === "metric" && (
        <>
          <label>
            目标下限
            <input
              type="number"
              step="any"
              name="target"
              className={field}
              required
              defaultValue={defaultRule?.target ?? ""}
            />
          </label>
          <label>
            单位
            <input
              name="unit"
              className={field}
              required
              defaultValue={defaultRule?.unit ?? ""}
            />
          </label>
          <p className="sm:col-span-2">期末 JSON 的分子除以分母，需注明业务日、单位、来源和样本完整性。</p>
        </>
      )}
      {lockIdentity && (
        <p className="sm:col-span-2 text-[11px] text-amber-700">
          该验收项已有提交证据，仅支持调整要求说明、起止日期或指标下限，不可变更类型、关联阶段与文件名。
        </p>
      )}
    </>
  );
}

export function GoalOversightPanel({ detail, employees, refresh, notify }: {
  detail: GoalBoardDetail;
  employees: DigitalEmployee[];
  refresh: () => Promise<void>;
  notify: (text: string, tone?: ToastTone) => void;
}) {
  const { goal, milestones, oversight: data } = detail;
  const [kind, setKind] = useState<ObjectiveRule["kind"]>("delivery");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingKind, setEditingKind] = useState<ObjectiveRule["kind"]>("delivery");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const now = new Date();
  const today = new Date(now.getTime() - now.getTimezoneOffset() * 60000).toISOString().slice(0, 10);
  if (!data) return null;
  const editable = goal.status === "active" && ["planning", "awaiting_approval"].includes(goal.planningPhase ?? "");
  const runAction = async (fn: () => Promise<unknown>, after?: () => void) => {
    setBusy(true);
    try {
      await fn();
      after?.();
      await refresh();
    } catch (err) {
      notify(errText(err), "error");
    } finally {
      setBusy(false);
    }
  };
  const readRule = (form: HTMLFormElement, currentKind: ObjectiveRule["kind"], fallback?: ObjectiveRule): ObjectiveRule => {
    const values = new FormData(form);
    const value = (k: string) => String(values.get(k) ?? "").trim();
    return {
      kind: currentKind,
      title: value("title"),
      milestoneId: value("milestoneId") || fallback?.milestoneId || "",
      filename: value("filename") || fallback?.filename || "",
      startDay: value("startDay"),
      endDay: value("endDay") || null,
      target: currentKind === "metric" ? Number(value("target")) : null,
      unit: currentKind === "metric" ? value("unit") || null : null,
    };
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
      void runAction(() => api.resolveGoalDecision(goal.id, d.id, answer), () => form.reset());
    }}>
      <p className="whitespace-pre-wrap break-words">{d.reason}</p>
      <div className="flex gap-2">
        <input name="answer" aria-label="决策回复" required className={field} placeholder="回复负责人。扩大授权需重新审批计划" />
        <button className={action + " shrink-0"} disabled={busy}>回复</button>
      </div>
    </form>)}
    {data.assessments.map(a => {
      const isEditing = editable && editingId === a.id;
      const hasRecords = a.files.length > 0;
      return <details key={a.id} open={isEditing || undefined} className="rounded-lg bg-slate-50 p-2">
        <summary className="cursor-pointer break-words">
          {names[a.rule.kind]} · {a.rule.title} · {states[a.status]} · 有效 {a.verified}/{a.expected} · 逾期补交 {a.late}
        </summary>
        <div className="mt-2 space-y-1.5 break-all">
          <p>{a.rule.startDay} 至 {a.rule.endDay ?? "持续"} · {a.rule.filename}</p>
          {a.rule.kind === "metric" && <p>目标下限 {a.rule.target} {a.rule.unit} · 期末值 {a.actual ?? "待核实"}</p>}
          <p>验收项 ID {a.id}</p>
          {a.files.map(f => <p key={f.path}>{f.period ?? f.day} {f.current ? "已核对" : "版本失效"} · {f.path}</p>)}
          {editable && !isEditing && (
            <div className="flex flex-wrap items-center gap-2 pt-1">
              <button
                type="button"
                className={subtleBtn}
                disabled={busy}
                onClick={() => {
                  setConfirmDeleteId(null);
                  setEditingId(a.id);
                  setEditingKind(a.rule.kind);
                }}
              >
                编辑验收项
              </button>
              {!hasRecords && (
                confirmDeleteId === a.id ? (
                  <>
                    <button
                      type="button"
                      className={dangerBtn}
                      disabled={busy}
                      onClick={() => {
                        void runAction(
                          () => api.deleteGoalObjective(goal.id, a.id),
                          () => {
                            setConfirmDeleteId(null);
                            notify("已删除验收项", "success");
                          },
                        );
                      }}
                    >
                      确认删除
                    </button>
                    <button
                      type="button"
                      className={subtleBtn}
                      disabled={busy}
                      onClick={() => setConfirmDeleteId(null)}
                    >
                      取消
                    </button>
                  </>
                ) : (
                  <button
                    type="button"
                    className={dangerBtn}
                    disabled={busy}
                    onClick={() => setConfirmDeleteId(a.id)}
                  >
                    删除验收项
                  </button>
                )
              )}
            </div>
          )}
          {isEditing && (
            <form
              key={a.id}
              className="mt-2 grid grid-cols-1 gap-2 rounded-lg border border-indigo-200 bg-white p-2.5 sm:grid-cols-2"
              onSubmit={(event) => {
                event.preventDefault();
                const rule = readRule(event.currentTarget, editingKind, a.rule);
                void runAction(
                  () => api.updateGoalObjective(goal.id, a.id, rule),
                  () => {
                    setEditingId(null);
                    notify("已更新验收项", "success");
                  },
                );
              }}
            >
              <ObjectiveRuleFields
                kind={editingKind}
                onKindChange={setEditingKind}
                milestones={milestones}
                defaultRule={a.rule}
                today={today}
                lockIdentity={hasRecords}
              />
              <div className="flex items-center gap-2 sm:col-span-2">
                <button className={action} disabled={busy}>保存修改</button>
                <button
                  type="button"
                  className={subtleBtn}
                  disabled={busy}
                  onClick={() => setEditingId(null)}
                >
                  取消
                </button>
              </div>
            </form>
          )}
        </div>
      </details>;
    })}
    {editable && milestones.length > 0 && <details>
      <summary className="cursor-pointer font-medium text-indigo-700">添加验收项</summary>
      <form className="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-2" onSubmit={event => {
        event.preventDefault();
        const form = event.currentTarget;
        const rule = readRule(form, kind);
        void runAction(() => api.configureGoalObjective(goal.id, rule), () => form.reset());
      }}>
        <ObjectiveRuleFields
          kind={kind}
          onKindChange={setKind}
          milestones={milestones}
          today={today}
        />
        <button className={action + " justify-self-start"} disabled={busy}>保存验收项</button>
      </form>
    </details>}
    {data.assignments.length > 0 && <details>
      <summary className="cursor-pointer">最近岗位分配</summary>
      {data.assignments.map((a,i) => <p key={i} className="mt-1 break-words">{a.at} · {employees.find(e => e.id === a.employeeId)?.name ?? a.employeeId} · {detail.tasks.find(t => t.id === a.taskId)?.title ?? a.taskId} · {a.reason}</p>)}
    </details>}
  </section>;
}
