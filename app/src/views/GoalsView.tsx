import { useCallback, useEffect, useMemo, useState } from "react";
import {
  CheckCircle2,
  Clock,
  Loader2,
  MessageSquare,
  Pause,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Save,
  Search,
  Sparkles,
  Target,
  Trash2,
  X,
} from "lucide-react";
import { api } from "../lib/api";
import { useConfirm } from "../lib/confirm";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  ChatGroup,
  DigitalEmployee,
  Goal,
  GoalInput,
  ToastTone,
} from "../lib/types";
import { cn, errText } from "../lib/utils";
import {
  EmptyState,
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
} from "../components/ui";

type StatusFilter = "all" | "active" | "paused" | "completed";

function formatSchedule(kind: string, value: string): string {
  if (kind === "daily") return `每日 ${value}`;
  if (kind === "weekly") return `每周 ${value}`;
  return `每 ${value} 分钟`;
}

export default function GoalsView({
  notify,
  onOpenGroup,
}: {
  notify: (message: string, tone?: ToastTone) => void;
  onOpenGroup: (groupId: string) => void;
}) {
  const confirm = useConfirm();
  const [goals, setGoals] = useState<Goal[]>([]);
  const [groups, setGroups] = useState<ChatGroup[]>([]);
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [loading, setLoading] = useState(true);
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [keyword, setKeyword] = useState("");
  const [runningGoalId, setRunningGoalId] = useState<string | null>(null);

  // 行内快捷编辑活状态看板
  const [editingStateId, setEditingStateId] = useState<string | null>(null);
  const [stateDraft, setStateDraft] = useState("");
  const [savingState, setSavingState] = useState(false);

  // 新建 / 编辑长期目标弹窗
  const [modalOpen, setModalOpen] = useState(false);
  const [editingGoal, setEditingGoal] = useState<Goal | null>(null);
  const [savingGoal, setSavingGoal] = useState(false);
  const [form, setForm] = useState<{
    title: string;
    description: string;
    successCriteria: string;
    groupId: string;
    ownerEmployeeId: string;
    status: "active" | "paused" | "completed" | "archived";
    scheduleKind: "daily" | "weekly" | "interval";
    scheduleValue: string;
    maxHops: number;
    dailyTurnBudget: number;
    currentState: string;
  }>({
    title: "",
    description: "",
    successCriteria: "",
    groupId: "",
    ownerEmployeeId: "",
    status: "active",
    scheduleKind: "daily",
    scheduleValue: "09:30",
    maxHops: 3,
    dailyTurnBudget: 8,
    currentState: "",
  });

  const loadAll = useCallback(async () => {
    try {
      const [gList, grpList, empList] = await Promise.all([
        api.listGoals(null),
        api.listChatGroups(),
        api.listEmployees(false),
      ]);
      setGoals(gList);
      setGroups(grpList);
      setEmployees(empList);
    } catch (err) {
      notify(`加载长期目标失败：${errText(err)}`, "error");
    } finally {
      setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  useTauriEvent("goals-changed", () => {
    void loadAll();
  });
  useTauriEvent("chat-groups-changed", () => {
    void loadAll();
  });
  useTauriEvent("employees-changed", () => {
    void loadAll();
  });

  const groupMap = useMemo(() => {
    const m = new Map<string, ChatGroup>();
    for (const g of groups) m.set(g.id, g);
    return m;
  }, [groups]);

  const employeeMap = useMemo(() => {
    const m = new Map<string, DigitalEmployee>();
    for (const e of employees) m.set(e.id, e);
    return m;
  }, [employees]);

  const enabledEmployees = useMemo(
    () => employees.filter((e) => e.enabled),
    [employees],
  );

  const selectedGroupMembers = useMemo(() => {
    const grp = groupMap.get(form.groupId);
    if (!grp || grp.memberIds.length === 0) return enabledEmployees;
    const set = new Set(grp.memberIds);
    const list = enabledEmployees.filter((e) => set.has(e.id));
    return list.length > 0 ? list : enabledEmployees;
  }, [form.groupId, groupMap, enabledEmployees]);

  const filteredGoals = useMemo(() => {
    const q = keyword.trim().toLowerCase();
    return goals.filter((g) => {
      if (g.status === "archived") return false;
      if (statusFilter !== "all" && g.status !== statusFilter) return false;
      if (!q) return true;
      const grpName = groupMap.get(g.groupId)?.name.toLowerCase() ?? "";
      const ownerName = employeeMap.get(g.ownerEmployeeId)?.name.toLowerCase() ?? "";
      return (
        g.title.toLowerCase().includes(q) ||
        g.description.toLowerCase().includes(q) ||
        g.currentState.toLowerCase().includes(q) ||
        grpName.includes(q) ||
        ownerName.includes(q)
      );
    });
  }, [goals, statusFilter, keyword, groupMap, employeeMap]);

  const stats = useMemo(() => {
    const visible = goals.filter((g) => g.status !== "archived");
    const active = visible.filter((g) => g.status === "active");
    const paused = visible.filter((g) => g.status === "paused").length;
    const completed = visible.filter((g) => g.status === "completed").length;
    const turnsUsed = active.reduce((acc, g) => acc + g.turnsUsedToday, 0);
    const turnsBudget = active.reduce((acc, g) => acc + g.dailyTurnBudget, 0);
    const nextHeartbeat = active
      .map((g) => g.nextHeartbeatAt)
      .filter((v): v is string => Boolean(v))
      .sort()[0] ?? null;
    return {
      total: visible.length,
      activeCount: active.length,
      paused,
      completed,
      turnsUsed,
      turnsBudget,
      nextHeartbeat,
    };
  }, [goals]);

  const openCreateModal = () => {
    const defaultGroup = groups[0] ?? null;
    const defaultOwner =
      defaultGroup && defaultGroup.memberIds.length > 0
        ? defaultGroup.memberIds[0]
        : (enabledEmployees[0]?.id ?? "");
    setEditingGoal(null);
    setForm({
      title: "",
      description: "",
      successCriteria: "",
      groupId: defaultGroup?.id ?? "",
      ownerEmployeeId: defaultOwner,
      status: "active",
      scheduleKind: "daily",
      scheduleValue: "09:30",
      maxHops: 3,
      dailyTurnBudget: 8,
      currentState: "",
    });
    setModalOpen(true);
  };

  const openEditModal = (goal: Goal) => {
    setEditingGoal(goal);
    setForm({
      title: goal.title,
      description: goal.description,
      successCriteria: goal.successCriteria,
      groupId: goal.groupId,
      ownerEmployeeId: goal.ownerEmployeeId,
      status: (goal.status as "active" | "paused" | "completed" | "archived") || "active",
      scheduleKind: (goal.scheduleKind as "daily" | "weekly" | "interval") || "daily",
      scheduleValue: goal.scheduleValue || "09:30",
      maxHops: goal.maxHops || 3,
      dailyTurnBudget: goal.dailyTurnBudget || 8,
      currentState: goal.currentState || "",
    });
    setModalOpen(true);
  };

  const handleSaveGoal = async () => {
    const title = form.title.trim();
    if (!title) {
      notify("请填写长期目标标题", "error");
      return;
    }
    if (!form.groupId) {
      notify("请先创建并选择一个聊天群组", "error");
      return;
    }
    const ownerEmployeeId = form.ownerEmployeeId || selectedGroupMembers[0]?.id || "";
    if (!ownerEmployeeId) {
      notify("请为目标指定一位牵头数字员工", "error");
      return;
    }
    setSavingGoal(true);
    try {
      const grp = groupMap.get(form.groupId);
      const payload: GoalInput = {
        title,
        description: form.description.trim(),
        successCriteria: form.successCriteria.trim(),
        status: form.status,
        groupId: form.groupId,
        ownerEmployeeId,
        workDir: grp?.defaultWorkDir ?? null,
        scheduleKind: form.scheduleKind,
        scheduleValue: form.scheduleValue.trim() || "09:30",
        maxHops: Math.max(1, Math.min(8, Number(form.maxHops) || 3)),
        dailyTurnBudget: Math.max(1, Math.min(50, Number(form.dailyTurnBudget) || 8)),
        currentState: form.currentState.trim(),
      };
      if (editingGoal) {
        await api.updateGoal(editingGoal.id, payload);
        notify("长期目标已更新", "success");
      } else {
        await api.createGoal(payload);
        notify("长期目标已创建，调度器将按设定频率自动发起站会", "success");
      }
      setModalOpen(false);
      await loadAll();
    } catch (err) {
      notify(`保存长期目标失败：${errText(err)}`, "error");
    } finally {
      setSavingGoal(false);
    }
  };

  const handleRunNow = async (goal: Goal) => {
    setRunningGoalId(goal.id);
    try {
      await api.runGoalHeartbeatNow(goal.id);
      notify(`已发起「${goal.title}」站会，AI 团队正在群内自主协同`, "success");
      await loadAll();
    } catch (err) {
      notify(`发起站会失败：${errText(err)}`, "error");
    } finally {
      setRunningGoalId(null);
    }
  };

  const handleToggleStatus = async (goal: Goal) => {
    const nextStatus = goal.status === "active" ? "paused" : "active";
    try {
      await api.updateGoal(goal.id, {
        title: goal.title,
        description: goal.description,
        successCriteria: goal.successCriteria,
        status: nextStatus,
        groupId: goal.groupId,
        ownerEmployeeId: goal.ownerEmployeeId,
        workDir: goal.workDir ?? null,
        scheduleKind: goal.scheduleKind,
        scheduleValue: goal.scheduleValue,
        maxHops: goal.maxHops,
        dailyTurnBudget: goal.dailyTurnBudget,
        currentState: goal.currentState,
      });
      notify(nextStatus === "active" ? "已恢复每日自动站会" : "已暂停自动巡检", "success");
      await loadAll();
    } catch (err) {
      notify(`切换目标状态失败：${errText(err)}`, "error");
    }
  };

  const handleMarkCompleted = async (goal: Goal) => {
    try {
      await api.updateGoal(goal.id, {
        title: goal.title,
        description: goal.description,
        successCriteria: goal.successCriteria,
        status: "completed",
        groupId: goal.groupId,
        ownerEmployeeId: goal.ownerEmployeeId,
        workDir: goal.workDir ?? null,
        scheduleKind: goal.scheduleKind,
        scheduleValue: goal.scheduleValue,
        maxHops: goal.maxHops,
        dailyTurnBudget: goal.dailyTurnBudget,
        currentState: goal.currentState,
      });
      notify(`已将「${goal.title}」标记为已完成`, "success");
      await loadAll();
    } catch (err) {
      notify(`更新目标状态失败：${errText(err)}`, "error");
    }
  };

  const handleDelete = async (goal: Goal) => {
    const ok = await confirm({
      title: "删除长期目标",
      message: `确定要删除「${goal.title}」吗？群聊中的历史站会记录不会被删除。`,
      confirmLabel: "删除",
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteGoal(goal.id);
      notify("已删除长期目标", "success");
      await loadAll();
    } catch (err) {
      notify(`删除长期目标失败：${errText(err)}`, "error");
    }
  };

  const handleSaveInlineState = async (goalId: string) => {
    setSavingState(true);
    try {
      await api.updateGoalState(goalId, stateDraft.trim());
      setEditingStateId(null);
      notify("已更新目标进展看板", "success");
      await loadAll();
    } catch (err) {
      notify(`更新进展失败：${errText(err)}`, "error");
    } finally {
      setSavingState(false);
    }
  };

  return (
    <div className="flex h-full flex-col">
      <header className="border-b border-slate-200/80 bg-white/80 px-8 py-5 backdrop-blur">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="flex items-center gap-2 text-lg font-bold text-slate-900">
              <Target size={20} className="text-indigo-600" />
              长期目标总览
            </h1>
            <p className="mt-0.5 text-xs text-slate-500">
              跨群统一管理 AI 团队的长期目标、每日站会心跳、协作轮次预算与实时进展看板
            </p>
          </div>
          <div className="flex items-center gap-2">
            <SecondaryButton onClick={() => void loadAll()}>
              <RefreshCw size={13} /> 刷新
            </SecondaryButton>
            <PrimaryButton onClick={openCreateModal} disabled={groups.length === 0}>
              <Plus size={14} /> 新建长期目标
            </PrimaryButton>
          </div>
        </div>

        {/* KPI 指标条 */}
        <div className="mt-4 grid grid-cols-2 gap-3 lg:grid-cols-4">
          <div className="rounded-xl border border-slate-200/80 bg-slate-50/70 px-4 py-3">
            <p className="text-[11px] font-medium text-slate-500">进行中目标</p>
            <p className="mt-1 text-xl font-bold text-indigo-600">{stats.activeCount}</p>
            <p className="mt-0.5 text-[10px] text-slate-400">
              暂停 {stats.paused} · 已完成 {stats.completed}
            </p>
          </div>
          <div className="rounded-xl border border-slate-200/80 bg-slate-50/70 px-4 py-3">
            <p className="text-[11px] font-medium text-slate-500">今日自主协作轮次</p>
            <p className="mt-1 text-xl font-bold text-slate-800">
              {stats.turnsUsed}
              <span className="text-xs font-normal text-slate-400"> / {stats.turnsBudget || 0}</span>
            </p>
            <p className="mt-0.5 text-[10px] text-slate-400">所有活跃目标当日已用 / 总预算</p>
          </div>
          <div className="rounded-xl border border-slate-200/80 bg-slate-50/70 px-4 py-3">
            <p className="text-[11px] font-medium text-slate-500">下次自动站会</p>
            <p className="mt-1 text-sm font-semibold text-slate-800">
              {stats.nextHeartbeat ? stats.nextHeartbeat.slice(5, 16) : "暂无排期"}
            </p>
            <p className="mt-0.5 text-[10px] text-slate-400">由后台调度器按时唤醒牵头人</p>
          </div>
          <div className="rounded-xl border border-slate-200/80 bg-slate-50/70 px-4 py-3">
            <p className="text-[11px] font-medium text-slate-500">覆盖群组</p>
            <p className="mt-1 text-xl font-bold text-slate-800">
              {new Set(goals.filter((g) => g.status !== "archived").map((g) => g.groupId)).size}
              <span className="text-xs font-normal text-slate-400"> / {groups.length}</span>
            </p>
            <p className="mt-0.5 text-[10px] text-slate-400">已绑定长期目标的群组数</p>
          </div>
        </div>

        {/* 筛选条 */}
        <div className="mt-4 flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5">
            {(
              [
                { key: "all", label: `全部 (${stats.total})` },
                { key: "active", label: `进行中 (${stats.activeCount})` },
                { key: "paused", label: `已暂停 (${stats.paused})` },
                { key: "completed", label: `已完成 (${stats.completed})` },
              ] as Array<{ key: StatusFilter; label: string }>
            ).map((tab) => (
              <button
                key={tab.key}
                type="button"
                onClick={() => setStatusFilter(tab.key)}
                className={cn(
                  "rounded-lg px-3 py-1.5 text-xs font-medium transition",
                  statusFilter === tab.key
                    ? "bg-indigo-600 text-white shadow-xs"
                    : "bg-slate-100 text-slate-600 hover:bg-slate-200/70",
                )}
              >
                {tab.label}
              </button>
            ))}
          </div>
          <div className="relative w-64">
            <Search
              size={13}
              className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-slate-400"
            />
            <input
              value={keyword}
              onChange={(e) => setKeyword(e.target.value)}
              placeholder="搜索目标、群组、牵头人或进展…"
              className={cn(inputClass, "pl-8 py-1.5 text-xs")}
            />
          </div>
        </div>
      </header>

      <div className="flex-1 overflow-y-auto px-8 py-6">
        {loading ? (
          <div className="flex justify-center py-20 text-slate-400">
            <Loader2 className="animate-spin" />
          </div>
        ) : filteredGoals.length === 0 ? (
          <EmptyState
            icon={<Target size={22} />}
            title={
              groups.length === 0
                ? "请先在「聊天群组」中创建一个团队群"
                : keyword.trim() || statusFilter !== "all"
                  ? "没有匹配的长期目标"
                  : "还没有设定长期目标"
            }
            description={
              groups.length === 0
                ? "长期目标需要绑定到一个包含数字员工的聊天群组，才能每日自动站会并互相 @ 协作。"
                : "创建一个长期目标后，牵头数字员工将按设定时间自动巡检、在群内主动 @ 同事核对并更新进展看板。"
            }
            action={
              groups.length > 0 ? (
                <PrimaryButton onClick={openCreateModal}>
                  <Plus size={14} /> 新建第一个长期目标
                </PrimaryButton>
              ) : undefined
            }
          />
        ) : (
          <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
            {filteredGoals.map((goal) => {
              const group = groupMap.get(goal.groupId);
              const owner = employeeMap.get(goal.ownerEmployeeId);
              const pct = Math.min(
                100,
                Math.round((goal.turnsUsedToday / Math.max(1, goal.dailyTurnBudget)) * 100),
              );
              const statusMeta =
                goal.status === "active"
                  ? { label: "进行中", cls: "bg-emerald-50 text-emerald-700 ring-emerald-200/70" }
                  : goal.status === "paused"
                    ? { label: "已暂停", cls: "bg-amber-50 text-amber-700 ring-amber-200/70" }
                    : { label: "已完成", cls: "bg-slate-100 text-slate-600 ring-slate-200/70" };
              const isEditingState = editingStateId === goal.id;

              return (
                <div
                  key={goal.id}
                  className="flex flex-col justify-between rounded-2xl border border-slate-200/90 bg-white p-5 shadow-xs transition hover:border-indigo-200"
                >
                  <div>
                    <div className="flex items-start justify-between gap-3">
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-2">
                          <h2 className="text-sm font-bold text-slate-900">{goal.title}</h2>
                          <span
                            className={cn(
                              "rounded-full px-2 py-0.5 text-[10px] font-semibold ring-1",
                              statusMeta.cls,
                            )}
                          >
                            {statusMeta.label}
                          </span>
                        </div>
                        <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-slate-500">
                          <button
                            type="button"
                            onClick={() => onOpenGroup(goal.groupId)}
                            className="inline-flex items-center gap-1 font-medium text-indigo-600 hover:underline"
                          >
                            <MessageSquare size={11} />
                            {group?.name ?? "未命名群组"}
                          </button>
                          <span>
                            牵头人：{owner ? `${owner.name} (@${owner.handle})` : "未指定"}
                          </span>
                          <span className="inline-flex items-center gap-1">
                            <Clock size={11} />
                            {formatSchedule(goal.scheduleKind, goal.scheduleValue)}
                          </span>
                        </div>
                      </div>
                    </div>

                    {goal.description ? (
                      <p className="mt-2.5 text-xs leading-5 text-slate-600">
                        {goal.description}
                      </p>
                    ) : null}
                    {goal.successCriteria ? (
                      <p className="mt-1.5 text-[11px] text-slate-500">
                        <span className="font-medium text-slate-700">验收标准：</span>
                        {goal.successCriteria}
                      </p>
                    ) : null}

                    {/* 每日轮次预算进度条 */}
                    <div className="mt-3 rounded-xl bg-slate-50 px-3 py-2">
                      <div className="flex items-center justify-between text-[11px]">
                        <span className="text-slate-600">
                          今日自主协作轮次：
                          <span className="font-semibold text-indigo-600">
                            {goal.turnsUsedToday} / {goal.dailyTurnBudget}
                          </span>
                        </span>
                        <span className="text-slate-400">单轮最多 {goal.maxHops} 跳接力</span>
                      </div>
                      <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-slate-200">
                        <div
                          className={cn(
                            "h-full rounded-full transition-all",
                            pct >= 100
                              ? "bg-rose-500"
                              : pct >= 75
                                ? "bg-amber-500"
                                : "bg-indigo-500",
                          )}
                          style={{ width: `${pct}%` }}
                        />
                      </div>
                    </div>

                    {/* 活状态看板（支持行内编辑） */}
                    <div className="mt-3">
                      <div className="mb-1 flex items-center justify-between">
                        <span className="flex items-center gap-1 text-[11px] font-medium text-slate-500">
                          <Sparkles size={11} className="text-indigo-500" /> 最新进展与阻塞看板
                        </span>
                        {!isEditingState ? (
                          <button
                            type="button"
                            onClick={() => {
                              setEditingStateId(goal.id);
                              setStateDraft(goal.currentState || "");
                            }}
                            className="text-[10.5px] font-medium text-indigo-600 hover:underline"
                          >
                            快速编辑
                          </button>
                        ) : null}
                      </div>
                      {isEditingState ? (
                        <div className="space-y-2">
                          <textarea
                            rows={4}
                            value={stateDraft}
                            onChange={(e) => setStateDraft(e.target.value)}
                            className={cn(inputClass, "text-xs")}
                            placeholder="记录当前阶段、已完成项、阻塞点与下一步…"
                          />
                          <div className="flex justify-end gap-1.5">
                            <SecondaryButton
                              onClick={() => setEditingStateId(null)}
                              className="px-2.5 py-1 text-[11px]"
                            >
                              <X size={11} /> 取消
                            </SecondaryButton>
                            <PrimaryButton
                              onClick={() => void handleSaveInlineState(goal.id)}
                              disabled={savingState}
                              className="px-2.5 py-1 text-[11px]"
                            >
                              <Save size={11} /> {savingState ? "保存中…" : "保存看板"}
                            </PrimaryButton>
                          </div>
                        </div>
                      ) : (
                        <div className="max-h-36 overflow-y-auto whitespace-pre-wrap rounded-xl border border-slate-100 bg-slate-50/70 px-3 py-2 text-xs leading-5 text-slate-700">
                          {goal.currentState ||
                            "尚未记录进展，点击下方「立即站会」让牵头人建立首版基线。"}
                        </div>
                      )}
                    </div>
                  </div>

                  {/* 底部时间与操作区 */}
                  <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-slate-100 pt-3">
                    <div className="text-[10.5px] text-slate-400">
                      <span>
                        上次站会：{goal.lastHeartbeatAt ? goal.lastHeartbeatAt.slice(5, 16) : "未执行"}
                      </span>
                      {goal.status === "active" && goal.nextHeartbeatAt ? (
                        <span className="ml-2.5">
                          下次：{goal.nextHeartbeatAt.slice(5, 16)}
                        </span>
                      ) : null}
                    </div>
                    <div className="flex items-center gap-1.5">
                      <button
                        type="button"
                        onClick={() => void handleRunNow(goal)}
                        disabled={runningGoalId === goal.id}
                        className="inline-flex items-center gap-1 rounded-lg bg-indigo-600 px-2.5 py-1.5 text-[11px] font-medium text-white transition hover:bg-indigo-700 disabled:opacity-60"
                      >
                        {runningGoalId === goal.id ? (
                          <Loader2 size={11} className="animate-spin" />
                        ) : (
                          <Play size={11} />
                        )}
                        立即站会
                      </button>
                      <button
                        type="button"
                        onClick={() => onOpenGroup(goal.groupId)}
                        className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-[11px] font-medium text-slate-700 transition hover:border-indigo-300 hover:text-indigo-600"
                      >
                        <MessageSquare size={11} /> 进入群聊
                      </button>
                      {goal.status !== "completed" ? (
                        <button
                          type="button"
                          title={goal.status === "active" ? "暂停自动巡检" : "恢复自动巡检"}
                          onClick={() => void handleToggleStatus(goal)}
                          className="rounded-lg border border-slate-200 bg-white p-1.5 text-slate-500 transition hover:bg-slate-100 hover:text-slate-700"
                        >
                          {goal.status === "active" ? <Pause size={12} /> : <Play size={12} />}
                        </button>
                      ) : null}
                      {goal.status !== "completed" ? (
                        <button
                          type="button"
                          title="标记目标已完成"
                          onClick={() => void handleMarkCompleted(goal)}
                          className="rounded-lg border border-slate-200 bg-white p-1.5 text-emerald-600 transition hover:bg-emerald-50"
                        >
                          <CheckCircle2 size={12} />
                        </button>
                      ) : null}
                      <button
                        type="button"
                        title="编辑目标"
                        onClick={() => openEditModal(goal)}
                        className="rounded-lg border border-slate-200 bg-white p-1.5 text-slate-500 transition hover:bg-slate-100 hover:text-slate-700"
                      >
                        <Pencil size={12} />
                      </button>
                      <button
                        type="button"
                        title="删除目标"
                        onClick={() => void handleDelete(goal)}
                        className="rounded-lg border border-slate-200 bg-white p-1.5 text-slate-400 transition hover:border-rose-200 hover:bg-rose-50 hover:text-rose-600"
                      >
                        <Trash2 size={12} />
                      </button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* 新建 / 编辑长期目标弹窗 */}
      <Modal
        open={modalOpen}
        onClose={() => setModalOpen(false)}
        title={editingGoal ? `编辑长期目标 · ${editingGoal.title}` : "新建长期目标（自主站会）"}
        description="设定持续推进的团队目标与每日心跳频率，牵头数字员工将定期巡检并在群内主动 @ 同事协同"
        width="max-w-xl"
        footer={
          <>
            <SecondaryButton onClick={() => setModalOpen(false)}>取消</SecondaryButton>
            <PrimaryButton onClick={() => void handleSaveGoal()} disabled={savingGoal}>
              {savingGoal ? "保存中…" : editingGoal ? "保存目标" : "创建目标"}
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-3.5">
          <Field label="目标标题">
            <input
              value={form.title}
              onChange={(e) => setForm((p) => ({ ...p, title: e.target.value }))}
              placeholder="例如：持续推进 v0.4 发布与自动化回归测试"
              className={inputClass}
            />
          </Field>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="绑定聊天群组">
              <select
                value={form.groupId}
                onChange={(e) => {
                  const gid = e.target.value;
                  const grp = groupMap.get(gid);
                  const nextOwner =
                    grp && grp.memberIds.length > 0
                      ? grp.memberIds[0]
                      : (enabledEmployees[0]?.id ?? "");
                  setForm((p) => ({
                    ...p,
                    groupId: gid,
                    ownerEmployeeId: nextOwner,
                  }));
                }}
                className={inputClass}
              >
                {groups.map((grp) => (
                  <option key={grp.id} value={grp.id}>
                    {grp.name}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="站会牵头负责人（Owner）">
              <select
                value={form.ownerEmployeeId}
                onChange={(e) => setForm((p) => ({ ...p, ownerEmployeeId: e.target.value }))}
                className={inputClass}
              >
                {selectedGroupMembers.map((emp) => (
                  <option key={emp.id} value={emp.id}>
                    {emp.name} (@{emp.handle})
                  </option>
                ))}
              </select>
            </Field>
          </div>
          <Field label="目标说明与背景（可选）">
            <textarea
              rows={2}
              value={form.description}
              onChange={(e) => setForm((p) => ({ ...p, description: e.target.value }))}
              placeholder="告诉团队这个目标要解决什么问题、重点关注哪些模块"
              className={inputClass}
            />
          </Field>
          <Field label="完成验收标准（可选）">
            <input
              value={form.successCriteria}
              onChange={(e) => setForm((p) => ({ ...p, successCriteria: e.target.value }))}
              placeholder="例如：核心接口单测覆盖率 ≥85%，无高优 Bug"
              className={inputClass}
            />
          </Field>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <Field label="目标状态">
              <select
                value={form.status}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    status: e.target.value as "active" | "paused" | "completed" | "archived",
                  }))
                }
                className={inputClass}
              >
                <option value="active">进行中</option>
                <option value="paused">已暂停</option>
                <option value="completed">已完成</option>
              </select>
            </Field>
            <Field label="巡检周期">
              <select
                value={form.scheduleKind}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    scheduleKind: e.target.value as "daily" | "weekly" | "interval",
                    scheduleValue:
                      e.target.value === "daily"
                        ? "09:30"
                        : e.target.value === "weekly"
                          ? "MON 09:30"
                          : "240",
                  }))
                }
                className={inputClass}
              >
                <option value="daily">每日固定时间</option>
                <option value="weekly">每周固定时间</option>
                <option value="interval">固定间隔（分钟）</option>
              </select>
            </Field>
            <Field
              label="时间 / 间隔"
              hint={
                form.scheduleKind === "daily"
                  ? "HH:MM"
                  : form.scheduleKind === "weekly"
                    ? "MON 09:30"
                    : "正整数分钟"
              }
            >
              <input
                value={form.scheduleValue}
                onChange={(e) => setForm((p) => ({ ...p, scheduleValue: e.target.value }))}
                className={inputClass}
              />
            </Field>
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="单轮最大 @ 接力跳数" hint="防死循环护栏（建议 2~4）">
              <input
                type="number"
                min={1}
                max={8}
                value={form.maxHops}
                onChange={(e) => setForm((p) => ({ ...p, maxHops: Number(e.target.value) || 3 }))}
                className={inputClass}
              />
            </Field>
            <Field label="每日最大自主协作轮次" hint="防烧额度护栏（建议 6~15）">
              <input
                type="number"
                min={1}
                max={50}
                value={form.dailyTurnBudget}
                onChange={(e) =>
                  setForm((p) => ({ ...p, dailyTurnBudget: Number(e.target.value) || 8 }))
                }
                className={inputClass}
              />
            </Field>
          </div>
          <Field label="当前进展与阻塞看板（AI 每次站会可自动更新）">
            <textarea
              rows={3}
              value={form.currentState}
              onChange={(e) => setForm((p) => ({ ...p, currentState: e.target.value }))}
              placeholder="留空则由首次站会建立基线；也可手动填写当前阶段、阻塞点与下一步"
              className={inputClass}
            />
          </Field>
        </div>
      </Modal>
    </div>
  );
}
