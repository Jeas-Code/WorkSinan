import NewGoalModal, { BudgetEstimate } from "./goals/NewGoalModal";
import { summarizeGoalStats } from "./goals/goalStats";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Activity,
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Flag,
  ListChecks,
  Loader2,
  MessageSquare,
  Pause,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  ShieldAlert,
  Sparkles,
  Target,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { GoalOversightPanel } from "./goals/GoalOversightPanel";
import { api } from "../lib/api";
import { useConfirm } from "../lib/confirm";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  ChatGroup,
  DigitalEmployee,
  Goal,
  GoalBoardDetail,
  GoalEvent,
  GoalInput,
  GoalSuggestion,
  GoalMilestone,
  GoalMilestoneInput,
  GoalPlanningPhase,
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

function formatTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}

function planningPhaseMeta(phase?: string): { label: string; cls: string } {
  switch (phase) {
    case "planning":
      return { label: "规划拆解中", cls: "bg-sky-50 text-sky-700 ring-sky-200/70" };
    case "awaiting_approval":
      return { label: "待审批计划", cls: "bg-amber-50 text-amber-700 ring-amber-300/80" };
    case "verifying":
      return { label: "待整体验收", cls: "bg-violet-50 text-violet-700 ring-violet-200/70" };
    case "completed":
      return { label: "已验收完成", cls: "bg-emerald-50 text-emerald-700 ring-emerald-200/70" };
    default:
      return { label: "执行推进中", cls: "bg-indigo-50 text-indigo-700 ring-indigo-200/70" };
  }
}

function milestoneStatusMeta(status: string): { label: string; cls: string } {
  switch (status) {
    case "completed":
      return { label: "已完成", cls: "bg-emerald-50 text-emerald-700 ring-emerald-200/70" };
    case "in_progress":
      return { label: "进行中", cls: "bg-indigo-50 text-indigo-700 ring-indigo-200/70" };
    case "verifying":
      return { label: "验收中", cls: "bg-violet-50 text-violet-700 ring-violet-200/70" };
    case "blocked":
      return { label: "已阻塞", cls: "bg-rose-50 text-rose-700 ring-rose-200/70" };
    default:
      return { label: "待启动", cls: "bg-slate-100 text-slate-600 ring-slate-200/70" };
  }
}

function taskStatusMeta(status: string): { label: string; cls: string } {
  switch (status) {
    case "done":
      return { label: "已完成", cls: "bg-emerald-50 text-emerald-700" };
    case "running":
      return { label: "执行中", cls: "bg-indigo-50 text-indigo-700" };
    case "waiting_review":
      return { label: "待审核", cls: "bg-amber-50 text-amber-700" };
    case "failed":
      return { label: "失败", cls: "bg-rose-50 text-rose-700" };
    default:
      return { label: "待执行", cls: "bg-slate-100 text-slate-600" };
  }
}

function formatGoalEvent(ev: GoalEvent): { label: string; detail: string; tone: string } {
  const map: Record<string, { label: string; tone: string }> = {
    task_done: { label: "任务完成", tone: "text-emerald-700 bg-emerald-50" },
    task_failed: { label: "任务失败", tone: "text-rose-700 bg-rose-50" },
    task_waiting_review: { label: "待审核", tone: "text-amber-700 bg-amber-50" },
    task_clarification: { label: "人工澄清", tone: "text-amber-700 bg-amber-50" },
    task_escalated: { label: "返工升级", tone: "text-rose-700 bg-rose-50" },
    milestone_verified: { label: "里程碑通过", tone: "text-emerald-700 bg-emerald-50" },
    milestone_verify_failed: { label: "里程碑失败", tone: "text-rose-700 bg-rose-50" },
    milestone_review_requested: { label: "已派发语义审核", tone: "text-violet-700 bg-violet-50" },
    milestone_review_rejected: { label: "语义审核驳回", tone: "text-rose-700 bg-rose-50" },
    goal_stalled: { label: "目标停滞告警", tone: "text-amber-700 bg-amber-50" },
    goal_completed: { label: "整体验收结项", tone: "text-emerald-700 bg-emerald-50" },
    plan_approved: { label: "计划已批准", tone: "text-indigo-700 bg-indigo-50" },
    plan_revision_requested: { label: "计划退回修订", tone: "text-amber-700 bg-amber-50" },
  };
  const meta = map[ev.eventType] ?? {
    label: ev.eventType,
    tone: "text-slate-600 bg-slate-100",
  };
  let detail = "";
  try {
    const parsed = JSON.parse(ev.payloadJson || "{}") as Record<string, unknown>;
    const pick =
      parsed.title ?? parsed.feedback ?? parsed.reason ?? parsed.question ?? parsed.detail;
    if (typeof pick === "string" && pick.trim()) {
      detail = pick.trim();
    }
  } catch {
    detail = "";
  }
  return { label: meta.label, detail, tone: meta.tone };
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
  const [approvingGoalId, setApprovingGoalId] = useState<string | null>(null);
  const [compilingReportGoalId, setCompilingReportGoalId] = useState<string | null>(null);
  const [completingGoalId, setCompletingGoalId] = useState<string | null>(null);
  const [saveReportToKb, setSaveReportToKb] = useState(true);
  const [reportExpandedIds, setReportExpandedIds] = useState<Record<string, boolean>>({});

  // 退回修改计划的行内反馈输入
  const [revisingGoalId, setRevisingGoalId] = useState<string | null>(null);
  const [revisionFeedback, setRevisionFeedback] = useState("");
  const [submittingRevision, setSubmittingRevision] = useState(false);

  // 展开的结构化看板（里程碑 / 绑定任务 / 近期事件）
  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [boardDetails, setBoardDetails] = useState<Record<string, GoalBoardDetail>>({});
  const [loadingBoardIds, setLoadingBoardIds] = useState<Record<string, boolean>>({});

  // 行内快捷编辑活状态看板
  const [editingStateId, setEditingStateId] = useState<string | null>(null);
  const [stateDraft, setStateDraft] = useState("");
  const [savingState, setSavingState] = useState(false);

  // 新建 / 编辑长期目标弹窗
  const [modalOpen, setModalOpen] = useState(false);
  const [editingGoal, setEditingGoal] = useState<Goal | null>(null);
  const [savingGoal, setSavingGoal] = useState(false);
  const [conversion, setConversion] = useState<{ key: string; plan: GoalSuggestion }>();
  const [estimating, setEstimating] = useState(false);
  const [form, setForm] = useState<{
    title: string;
    description: string;
    successCriteria: string;
    groupId: string;
    ownerEmployeeId: string;
    status: "active" | "paused" | "completed" | "archived";
    planningPhase: GoalPlanningPhase;
    scheduleKind: "daily" | "weekly" | "interval";
    scheduleValue: string;
    maxHops: number;
    dailyTurnBudget: number;
    totalTokenBudget?: number;
    dailyTokenBudget: number;
    stallTimeoutMinutes: number;
    currentState: string;
  }>({
    title: "",
    description: "",
    successCriteria: "",
    groupId: "",
    ownerEmployeeId: "",
    status: "active",
    planningPhase: "planning",
    scheduleKind: "daily",
    scheduleValue: "09:30",
    maxHops: 3,
    dailyTurnBudget: 8,
    dailyTokenBudget: 0,
    stallTimeoutMinutes: 120,
    currentState: "",
  });

  // 新增 / 编辑里程碑弹窗
  const [msModalGoalId, setMsModalGoalId] = useState<string | null>(null);
  const [editingMs, setEditingMs] = useState<GoalMilestone | null>(null);
  const [savingMs, setSavingMs] = useState(false);
  const [msForm, setMsForm] = useState<{
    seq: number;
    title: string;
    description: string;
    acceptanceCriteria: string;
    verifyCmd: string;
    status: "pending" | "in_progress" | "verifying" | "completed" | "blocked";
    ownerEmployeeId: string;
    reviewerEmployeeId: string;
    requireReview: boolean;
  }>({
    seq: 1,
    title: "",
    description: "",
    acceptanceCriteria: "",
    verifyCmd: "",
    status: "pending",
    ownerEmployeeId: "",
    reviewerEmployeeId: "",
    requireReview: false,
  });

  const loadBoardDetail = useCallback(
    async (goalId: string) => {
      setLoadingBoardIds((prev) => ({ ...prev, [goalId]: true }));
      try {
        const detail = await api.getGoalBoardDetail(goalId);
        setBoardDetails((prev) => ({ ...prev, [goalId]: detail }));
      } catch (err) {
        notify(`加载目标看板详情失败：${errText(err)}`, "error");
      } finally {
        setLoadingBoardIds((prev) => ({ ...prev, [goalId]: false }));
      }
    },
    [notify],
  );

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

  const refreshExpandedBoards = useCallback(() => {
    const openGoalIds = Object.keys(expandedIds).filter((id) => expandedIds[id]);
    for (const gid of openGoalIds) {
      void loadBoardDetail(gid);
    }
  }, [expandedIds, loadBoardDetail]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  useTauriEvent("goals-changed", () => {
    void loadAll();
    refreshExpandedBoards();
  });
  useTauriEvent("tasks-changed", () => {
    refreshExpandedBoards();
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

  const milestoneGroup = groupMap.get(goals.find(g => g.id === msModalGoalId)?.groupId ?? "");
  const milestoneMembers = enabledEmployees.filter(e =>
    milestoneGroup && (!milestoneGroup.memberIds.length || milestoneGroup.memberIds.includes(e.id)));
  const selectedGroupMembers = useMemo(() => {
    const grp = groupMap.get(form.groupId);
    if (!grp || grp.memberIds.length === 0) return enabledEmployees;
    const set = new Set(grp.memberIds);
    const list = enabledEmployees.filter((e) => set.has(e.id));
    return list;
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

  const stats = useMemo(() => summarizeGoalStats(goals), [goals]);

  const toggleExpandBoard = (goalId: string) => {
    setExpandedIds((prev) => {
      const next = !prev[goalId];
      if (next) {
        void loadBoardDetail(goalId);
      }
      return { ...prev, [goalId]: next };
    });
  };

  const openCreateModal = () => {
    setEditingGoal(null);
    setModalOpen(true);
  };

  const conversionKey = JSON.stringify([editingGoal?.id, form.title, form.description, form.successCriteria, form.groupId]);
  const estimateConversion = async () => {
    if (!editingGoal || estimating) return;
    setEstimating(true);
    try {
      const plan = await api.suggestGoalPlan({
        title: form.title, description: form.description, successCriteria: form.successCriteria,
        groupId: form.groupId, ownerEmployeeId: form.ownerEmployeeId,
      });
      setConversion({ key: conversionKey, plan });
    } catch (err) {
      notify(errText(err), "error");
    } finally {
      setEstimating(false);
    }
  };

  const openEditModal = (goal: Goal) => {
    setConversion(undefined);
    setEditingGoal(goal);
    setForm({
      title: goal.title,
      description: goal.description,
      successCriteria: goal.successCriteria,
      groupId: goal.groupId,
      ownerEmployeeId: goal.ownerEmployeeId,
      status: (goal.status as "active" | "paused" | "completed" | "archived") || "active",
      planningPhase: (goal.planningPhase as GoalPlanningPhase) || "executing",
      scheduleKind: (goal.scheduleKind as "daily" | "weekly" | "interval") || "daily",
      scheduleValue: goal.scheduleValue || "09:30",
      maxHops: goal.maxHops || 3,
      dailyTurnBudget: goal.dailyTurnBudget,
      totalTokenBudget: goal.totalTokenBudget ?? undefined,
      dailyTokenBudget: goal.dailyTokenBudget ?? 0,
      stallTimeoutMinutes: goal.stallTimeoutMinutes ?? 120,
      currentState: goal.currentState || "",
    });
    setModalOpen(true);
  };

  const handleSaveGoal = async () => {
    if (!editingGoal) return;
    if (form.totalTokenBudget != null && (!Number.isSafeInteger(form.totalTokenBudget) || form.totalTokenBudget <= 0)) {
      notify("总预算须为正整数", "error");
      return;
    }
    if (form.totalTokenBudget != null && form.totalTokenBudget <= (editingGoal.totalTokensUsed ?? 0)) {
      notify("总预算须高于已用量，原有消耗不会重置", "error");
      return;
    }
    const title = form.title.trim();
    if (!title) {
      notify("请填写长期目标标题", "error");
      return;
    }
    if (!form.groupId) {
      notify("请先创建并选择一个聊天群组", "error");
      return;
    }
    const ownerEmployeeId = form.ownerEmployeeId;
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
        planningPhase: form.planningPhase,
        groupId: form.groupId,
        ownerEmployeeId,
        workDir: editingGoal.groupId === form.groupId ? editingGoal.workDir : grp?.defaultWorkDir ?? null,
        scheduleKind: form.scheduleKind,
        scheduleValue: form.scheduleValue.trim() || "09:30",
        maxHops: Math.max(1, Math.min(8, Number(form.maxHops) || 3)),
        totalTokenBudget: form.totalTokenBudget,
        dailyTurnBudget: form.totalTokenBudget == null ? Math.max(1, Math.min(50, Number(form.dailyTurnBudget) || 8)) : undefined,
        dailyTokenBudget: form.totalTokenBudget == null ? Math.max(0, Math.round(Number(form.dailyTokenBudget) || 0)) : undefined,
        stallTimeoutMinutes: form.stallTimeoutMinutes === 0 ? 0 : Math.max(5, Math.min(1440, Math.round(form.stallTimeoutMinutes))),
        currentState: form.currentState.trim(),
      };
      await api.updateGoal(editingGoal.id, payload);
      notify("长期目标已更新", "success");
      setModalOpen(false);
      await loadAll();
      refreshExpandedBoards();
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

  const handleApprovePlan = async (goal: Goal) => {
    setApprovingGoalId(goal.id);
    try {
      const draft = await api.getGoalBoardDetail(goal.id);
      const lines = draft.milestones.map(m => [
        "M" + m.seq + " " + m.title, m.acceptanceCriteria || "未设置验收标准",
        "执行 " + (employeeMap.get(m.ownerEmployeeId ?? "")?.name ?? "待分配"),
        "复核 " + (employeeMap.get(m.reviewerEmployeeId ?? "")?.name ?? "未指定"),
        m.verifyCmd ? "将运行命令 " + m.verifyCmd : "",
        m.requireReview || m.reviewerEmployeeId ? "独立复核" : "未要求独立复核",
      ].filter(Boolean).join(" · "));
      const approved = await confirm({
        title: "批准并启动目标",
        message: [
          draft.goal.title, draft.goal.successCriteria,
          "工作目录 " + (draft.goal.workDir || groupMap.get(draft.goal.groupId)?.defaultWorkDir || "工作区默认目录"),
          draft.goal.totalTokenBudget != null
            ? `目标总预算 ${draft.goal.totalTokenBudget.toLocaleString()} Token，已用 ${(draft.goal.totalTokensUsed ?? 0).toLocaleString()}，跨日累计`
            : "每日 " + draft.goal.dailyTurnBudget + " 轮，Token 预算 " + (draft.goal.dailyTokenBudget || "不限"),
          "目标负责人 " + (employeeMap.get(draft.goal.ownerEmployeeId)?.name ?? draft.goal.ownerEmployeeId),
          "授权本群可用员工在所列阶段执行，CLI 权限由本机工具配置决定。",
          ...lines,
          ...(draft.oversight?.assessments ?? []).map(({ rule: r }) =>
            [r.title, r.filename, r.startDay, r.endDay, r.kind === "metric" ? "下限 " + r.target + " " + r.unit : ""].filter(Boolean).join(" · "),
          ),
        ].filter(Boolean).join("\n"),
        confirmLabel: "确认授权并启动",
      });
      if (!approved) return;
      await api.approveGoalPlan(goal.id, draft.draftVersion, true);
      notify(`已批准「${goal.title}」执行计划`, "success");
      await loadAll();
      if (expandedIds[goal.id]) {
        void loadBoardDetail(goal.id);
      }
    } catch (err) {
      notify(`批准计划失败：${errText(err)}`, "error");
    } finally {
      setApprovingGoalId(null);
    }
  };

  const handleSubmitRevision = async (goal: Goal) => {
    setSubmittingRevision(true);
    try {
      await api.requestGoalPlanRevision(goal.id, revisionFeedback.trim());
      notify(`已退回「${goal.title}」计划，牵头人将按意见重新拆解`, "success");
      setRevisingGoalId(null);
      setRevisionFeedback("");
      await loadAll();
      if (expandedIds[goal.id]) {
        void loadBoardDetail(goal.id);
      }
    } catch (err) {
      notify(`退回修改失败：${errText(err)}`, "error");
    } finally {
      setSubmittingRevision(false);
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
        planningPhase: goal.planningPhase,
        groupId: goal.groupId,
        ownerEmployeeId: goal.ownerEmployeeId,
        workDir: goal.workDir ?? null,
        scheduleKind: goal.scheduleKind,
        scheduleValue: goal.scheduleValue,
        maxHops: goal.maxHops,
        dailyTurnBudget: goal.dailyTurnBudget,
        dailyTokenBudget: goal.dailyTokenBudget,
        stallTimeoutMinutes: goal.stallTimeoutMinutes,
        currentState: goal.currentState,
      });
      notify(nextStatus === "active" ? "已恢复每日自动站会" : "已暂停自动巡检", "success");
      await loadAll();
    } catch (err) {
      notify(`切换目标状态失败：${errText(err)}`, "error");
    }
  };

  const handleCompileFinalReport = async (goalId: string) => {
    setCompilingReportGoalId(goalId);
    try {
      const res = await api.compileGoalFinalReport(goalId);
      notify(`已生成最终交付报告：${res.reportPath}`, "success");
      setReportExpandedIds((prev) => ({ ...prev, [goalId]: true }));
      await loadBoardDetail(goalId);
      await loadAll();
    } catch (err) {
      notify(`汇编最终报告失败：${errText(err)}`, "error");
    } finally {
      setCompilingReportGoalId(null);
    }
  };

  const handleCompleteVerification = async (goal: Goal) => {
    setCompletingGoalId(goal.id);
    try {
      await api.completeGoalVerification(goal.id, saveReportToKb);
      notify(
        saveReportToKb
          ? `「${goal.title}」已完成整体验收，报告已沉淀至知识库`
          : `「${goal.title}」已完成整体验收并结项`,
        "success",
      );
      await loadAll();
      if (expandedIds[goal.id]) {
        void loadBoardDetail(goal.id);
      }
    } catch (err) {
      notify(`整体验收结项失败：${errText(err)}`, "error");
    } finally {
      setCompletingGoalId(null);
    }
  };

  const handleDelete = async (goal: Goal) => {
    const ok = await confirm({
      title: "删除长期目标",
      message: `确定要删除「${goal.title}」吗？其下里程碑与事件将被清理，关联任务会停用自动执行并保留任务本体。`,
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

  const openAddMilestoneModal = (goalId: string) => {
    const existing = boardDetails[goalId]?.milestones ?? [];
    const nextSeq =
      existing.length > 0 ? Math.max(...existing.map((m) => m.seq)) + 1 : 1;
    setMsModalGoalId(goalId);
    setEditingMs(null);
    setMsForm({
      seq: nextSeq,
      title: "",
      description: "",
      acceptanceCriteria: "",
      verifyCmd: "",
      status: existing.length === 0 ? "in_progress" : "pending",
      ownerEmployeeId: "",
      reviewerEmployeeId: "",
      requireReview: false,
    });
  };

  const openEditMilestoneModal = (goalId: string, ms: GoalMilestone) => {
    setMsModalGoalId(goalId);
    setEditingMs(ms);
    setMsForm({
      seq: ms.seq,
      title: ms.title,
      description: ms.description,
      acceptanceCriteria: ms.acceptanceCriteria,
      verifyCmd: ms.verifyCmd ?? "",
      status:
        (ms.status as "pending" | "in_progress" | "verifying" | "completed" | "blocked") ||
        "pending",
      ownerEmployeeId: ms.ownerEmployeeId ?? "",
      reviewerEmployeeId: ms.reviewerEmployeeId ?? "",
      requireReview: Boolean(ms.requireReview),
    });
  };

  const handleSaveMilestone = async () => {
    if (!msModalGoalId) return;
    const title = msForm.title.trim();
    if (!title) {
      notify("请填写里程碑标题", "error");
      return;
    }
    setSavingMs(true);
    try {
      const payload: GoalMilestoneInput = {
        id: editingMs?.id ?? null,
        seq: Math.max(1, Number(msForm.seq) || 1),
        title,
        description: msForm.description.trim(),
        acceptanceCriteria: msForm.acceptanceCriteria.trim(),
        verifyCmd: msForm.verifyCmd.trim() || null,
        status: msForm.status,
        ownerEmployeeId: msForm.ownerEmployeeId.trim(),
        reviewerEmployeeId: msForm.reviewerEmployeeId.trim(),
        requireReview: msForm.requireReview,
      };
      await api.upsertGoalMilestones(msModalGoalId, [payload]);
      notify(editingMs ? "里程碑已更新" : "已添加新里程碑", "success");
      const gid = msModalGoalId;
      setMsModalGoalId(null);
      setEditingMs(null);
      await loadBoardDetail(gid);
    } catch (err) {
      notify(`保存里程碑失败：${errText(err)}`, "error");
    } finally {
      setSavingMs(false);
    }
  };

  const handleCycleMilestoneStatus = async (goalId: string, ms: GoalMilestone) => {
    const nextStatus = "in_progress";
    try {
      await api.upsertGoalMilestones(goalId, [
        {
          id: ms.id,
          seq: ms.seq,
          title: ms.title,
          description: ms.description,
          acceptanceCriteria: ms.acceptanceCriteria,
          verifyCmd: ms.verifyCmd ?? null,
          status: nextStatus,
          blockedReason: null,
        },
      ]);
      await loadBoardDetail(goalId);
    } catch (err) {
      notify(`切换里程碑状态失败：${errText(err)}`, "error");
    }
  };

  const handleDeleteMilestone = async (goalId: string, ms: GoalMilestone) => {
    const ok = await confirm({
      title: "删除里程碑",
      message: `确定删除里程碑「M${ms.seq}. ${ms.title}」吗？只能移除规划中尚未绑定任务或验收项的阶段。`,
      confirmLabel: "删除",
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteGoalMilestone(goalId, ms.id);
      notify("已删除里程碑", "success");
      await loadBoardDetail(goalId);
    } catch (err) {
      notify(`删除里程碑失败：${errText(err)}`, "error");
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
              查看团队分工、全程预算、计划审批和阶段交付
            </p>
          </div>
          <div className="flex items-center gap-2">
            <SecondaryButton
              onClick={() => {
                void loadAll();
                refreshExpandedBoards();
              }}
            >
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
            <div className="mt-1 flex items-baseline gap-2">
              <p className="text-xl font-bold text-indigo-600">{stats.activeCount}</p>
              {stats.awaitingApproval > 0 ? (
                <span className="rounded-full bg-amber-100 px-2 py-0.5 text-[10px] font-semibold text-amber-700">
                  {stats.awaitingApproval} 待审批
                </span>
              ) : null}
            </div>
            <p className="mt-0.5 text-[10px] text-slate-400">
              暂停 {stats.paused} · 已完成 {stats.completed}
            </p>
          </div>
          <div className="rounded-xl border border-slate-200/80 bg-slate-50/70 px-4 py-3">
            {stats.budgetedCount > 0 ? (
              <>
                <p className="text-[11px] font-medium text-slate-500">进行中全程预算</p>
                <div className="mt-1 flex flex-wrap items-baseline gap-2">
                  <p className="text-xl font-bold tabular-nums text-slate-800">
                    {formatTokens(stats.totalUsedTokens)}
                    <span className="text-xs font-normal text-slate-400">
                      {" "}/ {formatTokens(stats.totalBudgetTokens)}
                    </span>
                  </p>
                  {stats.overBudgetCount > 0 ? (
                    <span className="rounded-full bg-rose-100 px-2 py-0.5 text-[10px] font-semibold text-rose-700">
                      {stats.overBudgetCount} 超预算
                    </span>
                  ) : stats.totalBudgetRatio != null ? (
                    <span
                      className={`rounded-full px-2 py-0.5 text-[10px] font-semibold ${
                        stats.totalBudgetRatio >= 80
                          ? "bg-amber-100 text-amber-700"
                          : "bg-indigo-100 text-indigo-700"
                      }`}
                    >
                      {stats.totalBudgetRatio}%
                    </span>
                  ) : null}
                </div>
                <p className="mt-0.5 text-[10px] text-slate-400">
                  累计协作 {stats.totalTurnsUsed} 轮
                  {stats.legacyCount > 0
                    ? ` · 旧目标今日 ${stats.dailyTurnsUsed} 轮 / ${formatTokens(stats.dailyTokensUsed)}`
                    : " · 跨日累计"}
                </p>
              </>
            ) : (
              <>
                <p className="text-[11px] font-medium text-slate-500">今日自主协作与 Token</p>
                <p className="mt-1 text-xl font-bold text-slate-800">
                  {stats.dailyTurnsUsed}
                  <span className="text-xs font-normal text-slate-400"> 轮</span>
                </p>
                <p className="mt-0.5 text-[10px] text-slate-400">
                  今日累计 Token：{formatTokens(stats.dailyTokensUsed)}
                </p>
              </>
            )}
          </div>
          <div className="rounded-xl border border-slate-200/80 bg-slate-50/70 px-4 py-3">
            <p className="text-[11px] font-medium text-slate-500">下次自动站会</p>
            <p className="mt-1 text-sm font-semibold text-slate-800">
              {stats.nextHeartbeat ? stats.nextHeartbeat.slice(5, 16) : "暂无排期"}
            </p>
            <p className="mt-0.5 text-[10px] text-slate-400">定时心跳 + 任务完成事件即时唤醒</p>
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
                : "创建一个长期目标后，牵头数字员工将先拆解里程碑计划等待审批，批准后按定时心跳与任务事件自动接力推进。"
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
              const total = goal.totalTokenBudget != null;
              const tokenBudget = goal.totalTokenBudget ?? goal.dailyTokenBudget ?? 0;
              const tokensUsed = (total ? goal.totalTokensUsed : goal.tokensUsedToday) ?? 0;
              const tokenPct =
                tokenBudget > 0 ? Math.min(100, Math.round((tokensUsed / tokenBudget) * 100)) : 0;
              const tokenExceeded = tokenBudget > 0 && tokensUsed >= tokenBudget;

              const statusMeta =
                goal.status === "active"
                  ? { label: "进行中", cls: "bg-emerald-50 text-emerald-700 ring-emerald-200/70" }
                  : goal.status === "paused"
                    ? { label: "已暂停", cls: "bg-amber-50 text-amber-700 ring-amber-200/70" }
                    : { label: "已完成", cls: "bg-slate-100 text-slate-600 ring-slate-200/70" };
              const phaseMeta = planningPhaseMeta(goal.planningPhase);
              const isEditingState = editingStateId === goal.id;
              const isExpanded = Boolean(expandedIds[goal.id]);
              const detail = boardDetails[goal.id];
              const loadingBoard = Boolean(loadingBoardIds[goal.id]);

              return (
                <div
                  key={goal.id}
                  className={cn(
                    "flex flex-col justify-between rounded-2xl border bg-white p-5 shadow-xs transition",
                    goal.planningPhase === "awaiting_approval" && goal.status !== "completed"
                      ? "border-amber-300 ring-1 ring-amber-100"
                      : "border-slate-200/90 hover:border-indigo-200",
                  )}
                >
                  <div>
                    <div className="flex items-start justify-between gap-3">
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <h2 className="text-sm font-bold text-slate-900">{goal.title}</h2>
                          <span
                            className={cn(
                              "rounded-full px-2 py-0.5 text-[10px] font-semibold ring-1",
                              statusMeta.cls,
                            )}
                          >
                            {statusMeta.label}
                          </span>
                          <span
                            className={cn(
                              "rounded-full px-2 py-0.5 text-[10px] font-semibold ring-1",
                              phaseMeta.cls,
                            )}
                          >
                            {phaseMeta.label}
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

                    {/* 计划待审批横幅 */}
                    {goal.status !== "completed" && goal.planningPhase === "awaiting_approval" ? (
                      <div className="mt-3 rounded-xl border border-amber-200 bg-amber-50/80 px-3.5 py-2.5">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex items-center gap-1.5 text-xs font-semibold text-amber-800">
                            <ShieldAlert size={14} className="shrink-0 text-amber-600" />
                            里程碑计划已提交，等待你的审批后启动执行
                          </div>
                          <div className="flex items-center gap-1.5">
                            <button
                              type="button"
                              onClick={() => void handleApprovePlan(goal)}
                              disabled={approvingGoalId === goal.id}
                              className="inline-flex items-center gap-1 rounded-lg bg-emerald-600 px-2.5 py-1 text-[11px] font-medium text-white transition hover:bg-emerald-700 disabled:opacity-60"
                            >
                              {approvingGoalId === goal.id ? (
                                <Loader2 size={11} className="animate-spin" />
                              ) : (
                                <Check size={11} />
                              )}
                              批准计划并启动
                            </button>
                            <button
                              type="button"
                              onClick={() => {
                                setRevisingGoalId(revisingGoalId === goal.id ? null : goal.id);
                                setRevisionFeedback("");
                              }}
                              className="inline-flex items-center gap-1 rounded-lg border border-amber-300 bg-white px-2.5 py-1 text-[11px] font-medium text-amber-800 transition hover:bg-amber-100"
                            >
                              <RotateCcw size={11} /> 退回修改
                            </button>
                          </div>
                        </div>
                        {revisingGoalId === goal.id ? (
                          <div className="mt-2.5 space-y-2 border-t border-amber-200/80 pt-2">
                            <textarea
                              rows={2}
                              value={revisionFeedback}
                              onChange={(e) => setRevisionFeedback(e.target.value)}
                              placeholder="填写计划调整建议（如补充验收命令、拆分粒度、优先级调整等）…"
                              className={cn(inputClass, "bg-white text-xs")}
                            />
                            <div className="flex justify-end gap-1.5">
                              <SecondaryButton
                                onClick={() => setRevisingGoalId(null)}
                                className="px-2.5 py-1 text-[11px]"
                              >
                                取消
                              </SecondaryButton>
                              <PrimaryButton
                                onClick={() => void handleSubmitRevision(goal)}
                                disabled={submittingRevision}
                                className="px-2.5 py-1 text-[11px]"
                              >
                                {submittingRevision ? "发送中…" : "发送修订意见"}
                              </PrimaryButton>
                            </div>
                          </div>
                        ) : null}
                      </div>
                    ) : null}

                    {/* 整体验收确认与最终报告横幅 */}
                    {goal.status !== "completed" && goal.planningPhase === "verifying" ? (
                      <div className="mt-3 space-y-2 rounded-xl border border-violet-200 bg-violet-50/70 px-3.5 py-2.5">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="flex items-center gap-1.5 text-xs font-semibold text-violet-800">
                            <CheckCircle2 size={14} className="text-violet-600" />
                            所有阶段里程碑已完成，可核验最终交付报告并结项
                          </span>
                          <div className="flex flex-wrap items-center gap-2">
                            <label className="inline-flex cursor-pointer items-center gap-1 text-[11px] text-violet-700">
                              <input
                                type="checkbox"
                                checked={saveReportToKb}
                                onChange={(e) => setSaveReportToKb(e.target.checked)}
                                className="h-3.5 w-3.5 rounded border-violet-300 text-violet-600"
                              />
                              沉淀至知识库
                            </label>
                            <button
                              type="button"
                              disabled={compilingReportGoalId === goal.id}
                              onClick={() => void handleCompileFinalReport(goal.id)}
                              className="inline-flex items-center gap-1 rounded-lg border border-violet-300 bg-white px-2.5 py-1 text-[11px] font-medium text-violet-700 transition hover:bg-violet-100 disabled:opacity-50"
                            >
                              {compilingReportGoalId === goal.id ? (
                                <Loader2 size={11} className="animate-spin" />
                              ) : (
                                <RefreshCw size={11} />
                              )}
                              重新汇编报告
                            </button>
                            <button
                              type="button"
                              disabled={completingGoalId === goal.id}
                              onClick={() => void handleCompleteVerification(goal)}
                              className="inline-flex items-center gap-1 rounded-lg bg-violet-600 px-2.5 py-1 text-[11px] font-medium text-white transition hover:bg-violet-700 disabled:opacity-50"
                            >
                              {completingGoalId === goal.id ? (
                                <Loader2 size={11} className="animate-spin" />
                              ) : (
                                <Check size={11} />
                              )}
                              确认整体验收完成
                            </button>
                          </div>
                        </div>
                        {goal.finalReportPath ? (
                          <div className="flex items-center justify-between text-[11px] text-violet-700">
                            <span className="truncate font-mono">
                              交付报告：{goal.finalReportPath}
                            </span>
                            <button
                              type="button"
                              onClick={() => {
                                if (!boardDetails[goal.id]) {
                                  void loadBoardDetail(goal.id);
                                }
                                setReportExpandedIds((prev) => ({
                                  ...prev,
                                  [goal.id]: !prev[goal.id],
                                }));
                              }}
                              className="shrink-0 font-medium underline hover:text-violet-900"
                            >
                              {reportExpandedIds[goal.id] ? "收起预览" : "预览报告"}
                            </button>
                          </div>
                        ) : null}
                        {reportExpandedIds[goal.id] && boardDetails[goal.id]?.finalReportContent ? (
                          <pre className="max-h-60 overflow-y-auto whitespace-pre-wrap rounded-lg border border-violet-200/80 bg-white p-2.5 font-mono text-[11px] leading-5 text-slate-700">
                            {boardDetails[goal.id].finalReportContent}
                          </pre>
                        ) : null}
                      </div>
                    ) : null}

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

                    <div className="mt-3 space-y-2 rounded-xl bg-slate-50 px-3 py-2.5">
                      <div>
                        <div className="flex items-center justify-between text-[11px]">
                          <span className="text-slate-600">
                            {total ? "累计协作轮次" : "今日自主协作轮次"}{" "}
                            <span className="font-semibold text-indigo-600">
                              {total ? goal.totalTurnsUsed : `${goal.turnsUsedToday} / ${goal.dailyTurnBudget}`}
                            </span>
                          </span>
                          <span className="text-slate-400">单轮最多 {goal.maxHops} 跳接力</span>
                        </div>
                        {!total && <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-slate-200">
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
                        </div>}
                      </div>

                      {tokenBudget > 0 || tokensUsed > 0 ? (
                        <div className="border-t border-slate-200/70 pt-2">
                          <div className="flex items-center justify-between text-[11px]">
                            <span className="text-slate-600">
                              {total ? "已用 / 目标总预算（Token）" : "今日 Token 消耗"}{" "}
                              <span
                                className={cn(
                                  "font-semibold",
                                  tokenExceeded ? "text-rose-600" : "text-slate-800",
                                )}
                              >
                                {formatTokens(tokensUsed)}
                                {tokenBudget > 0 ? ` / ${formatTokens(tokenBudget)}` : "（不限额）"}
                              </span>
                            </span>
                            {tokenExceeded ? (
                              <span className="rounded-full bg-rose-100 px-1.5 py-0.5 text-[10px] font-semibold text-rose-700">
                                {total ? "总预算已用完，请调整并重新审批" : "今日预算已用完"}
                              </span>
                            ) : tokenBudget > 0 ? (
                              <span className="text-slate-400">{total && `剩余 ${formatTokens(tokenBudget - tokensUsed)} · `}{tokenPct}%</span>
                            ) : null}
                          </div>
                          {tokenBudget > 0 ? (
                            <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-slate-200">
                              <div
                                className={cn(
                                  "h-full rounded-full transition-all",
                                  tokenPct >= 100
                                    ? "bg-rose-500"
                                    : tokenPct >= 80
                                      ? "bg-amber-500"
                                      : "bg-emerald-500",
                                )}
                                style={{ width: `${tokenPct}%` }}
                              />
                            </div>
                          ) : null}
                        </div>
                      ) : null}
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

                    {/* 展开式结构化看板（里程碑 / 绑定任务 / 近期事件） */}
                    <div className="mt-3">
                      <button
                        type="button"
                        onClick={() => toggleExpandBoard(goal.id)}
                        className="flex w-full items-center justify-between rounded-xl border border-slate-200/80 bg-slate-50/60 px-3 py-2 text-left text-[11.5px] font-medium text-slate-700 transition hover:border-indigo-200 hover:bg-indigo-50/40"
                      >
                        <span className="flex items-center gap-1.5">
                          <Flag size={12} className="text-indigo-500" />
                          阶段里程碑、绑定任务与事件流
                          {detail ? (
                            <span className="text-[10.5px] font-normal text-slate-400">
                              （里程碑 {detail.milestones.filter((m) => m.status === "completed").length}/
                              {detail.milestones.length} · 任务 {detail.tasks.length}）
                            </span>
                          ) : null}
                        </span>
                        {isExpanded ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
                      </button>

                      {isExpanded ? (
                        <div className="mt-2 space-y-3 rounded-xl border border-slate-200/80 bg-slate-50/40 p-3">
                          {loadingBoard && !detail ? (
                            <div className="flex items-center justify-center gap-2 py-4 text-xs text-slate-400">
                              <Loader2 size={13} className="animate-spin" /> 加载目标看板…
                            </div>
                          ) : detail ? (
                            <>
                              <GoalOversightPanel detail={detail} employees={employees} notify={notify} refresh={() => loadBoardDetail(goal.id)} />
                              {/* 里程碑列表 */}
                              <div>
                                <div className="mb-1.5 flex items-center justify-between">
                                  <span className="flex items-center gap-1 text-[11px] font-semibold text-slate-700">
                                    <Flag size={11} className="text-indigo-500" />
                                    阶段里程碑 ({detail.milestones.length})
                                  </span>
                                  <button
                                    type="button"
                                    onClick={() => openAddMilestoneModal(goal.id)}
                                    className="inline-flex items-center gap-0.5 rounded-md bg-white px-2 py-0.5 text-[10.5px] font-medium text-indigo-600 ring-1 ring-indigo-200 transition hover:bg-indigo-50"
                                  >
                                    <Plus size={10} /> 添加里程碑
                                  </button>
                                </div>
                                {detail.milestones.length === 0 ? (
                                  <p className="rounded-lg bg-white px-2.5 py-2 text-[11px] text-slate-400">
                                    暂未拆解里程碑，可手动添加或点击「立即站会」让牵头人自动拆解。
                                  </p>
                                ) : (
                                  <div className="space-y-1.5">
                                    {detail.milestones.map((ms) => {
                                      const msMeta = milestoneStatusMeta(ms.status);
                                      const boundTasks = detail.tasks.filter(
                                        (t) => t.milestoneId === ms.id,
                                      );
                                      const doneBound = boundTasks.filter(
                                        (t) => t.status === "done",
                                      ).length;
                                      return (
                                        <div
                                          key={ms.id}
                                          className="rounded-lg border border-slate-200/80 bg-white px-2.5 py-2"
                                        >
                                          <div className="flex items-start justify-between gap-2">
                                            <div className="min-w-0 flex-1">
                                              <div className="flex flex-wrap items-center gap-1.5">
                                                <button
                                                  type="button"
                                                  title="开始或恢复里程碑" disabled={ms.status !== "pending" && ms.status !== "blocked"}
                                                  onClick={() =>
                                                    void handleCycleMilestoneStatus(goal.id, ms)
                                                  }
                                                  className={cn(
                                                    "rounded-full px-1.5 py-0.5 text-[10px] font-semibold ring-1 transition hover:opacity-80",
                                                    msMeta.cls,
                                                  )}
                                                >
                                                  {msMeta.label}
                                                </button>
                                                <span className="text-xs font-semibold text-slate-800">
                                                  M{ms.seq}. {ms.title}
                                                </span>
                                                {boundTasks.length > 0 ? (
                                                  <span className="text-[10px] text-slate-400">
                                                    任务 {doneBound}/{boundTasks.length}
                                                  </span>
                                                ) : null}
                                                {ms.ownerEmployeeId ? (
                                                  <span className="rounded bg-sky-50 px-1.5 py-0.5 text-[10px] font-medium text-sky-700">
                                                    阶段负责：{employeeMap.get(ms.ownerEmployeeId)?.name ?? ms.ownerEmployeeId}
                                                  </span>
                                                ) : null}
                                                {ms.requireReview || ms.reviewerEmployeeId ? (
                                                  <span className="rounded bg-violet-50 px-1.5 py-0.5 text-[10px] font-medium text-violet-700">
                                                    审核：{ms.reviewerEmployeeId ? (employeeMap.get(ms.reviewerEmployeeId)?.name ?? ms.reviewerEmployeeId) : "自动指派审核岗"}
                                                  </span>
                                                ) : null}
                                                {ms.status === "verifying" && ms.reviewTaskId ? (
                                                  <span className="rounded bg-amber-50 px-1.5 py-0.5 text-[10px] font-medium text-amber-700">
                                                    审查任务进行中
                                                  </span>
                                                ) : null}
                                              </div>
                                              {ms.acceptanceCriteria ? (
                                                <p className="mt-1 text-[11px] text-slate-500">
                                                  验收：{ms.acceptanceCriteria}
                                                </p>
                                              ) : null}
                                              {ms.verifyCmd ? (
                                                <p className="mt-1 inline-flex items-center gap-1 rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] text-slate-600">
                                                  <Terminal size={10} /> {ms.verifyCmd}
                                                </p>
                                              ) : null}
                                              {(ms.baselineArtifacts ?? []).length > 0 ? (
                                                <div className="mt-1.5 flex flex-wrap items-center gap-1">
                                                  <span className="text-[10px] font-medium text-emerald-700">
                                                    冻结基线：
                                                  </span>
                                                  {(ms.baselineArtifacts ?? []).map((b, idx) => (
                                                    <span
                                                      key={`${b.path}-${idx}`}
                                                      title={b.summary || b.path}
                                                      className="rounded bg-emerald-50 px-1.5 py-0.5 font-mono text-[10px] text-emerald-700 ring-1 ring-emerald-200/70"
                                                    >
                                                      {b.title || b.path}
                                                    </span>
                                                  ))}
                                                </div>
                                              ) : null}
                                              {ms.blockedReason ? (
                                                <p className="mt-1 flex items-start gap-1 rounded bg-rose-50 px-2 py-1 text-[10.5px] text-rose-700">
                                                  <AlertTriangle
                                                    size={11}
                                                    className="mt-0.5 shrink-0"
                                                  />
                                                  <span className="line-clamp-2">
                                                    {ms.blockedReason}
                                                  </span>
                                                </p>
                                              ) : null}
                                            </div>
                                            <div className="flex shrink-0 items-center gap-1">
                                              <button
                                                type="button"
                                                title="编辑里程碑"
                                                onClick={() => openEditMilestoneModal(goal.id, ms)}
                                                className="rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-600"
                                              >
                                                <Pencil size={11} />
                                              </button>
                                              <button
                                                type="button"
                                                title="删除里程碑"
                                                onClick={() => void handleDeleteMilestone(goal.id, ms)}
                                                className="rounded p-1 text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                                              >
                                                <Trash2 size={11} />
                                              </button>
                                            </div>
                                          </div>
                                        </div>
                                      );
                                    })}
                                  </div>
                                )}
                              </div>

                              {/* 强绑定子任务 */}
                              <div>
                                <div className="mb-1 flex items-center gap-1 text-[11px] font-semibold text-slate-700">
                                  <ListChecks size={11} className="text-indigo-500" />
                                  绑定子任务 ({detail.tasks.length})
                                </div>
                                {detail.tasks.length === 0 ? (
                                  <p className="rounded-lg bg-white px-2.5 py-1.5 text-[11px] text-slate-400">
                                    暂无强绑定到此目标的后台任务。
                                  </p>
                                ) : (
                                  <div className="max-h-36 space-y-1 overflow-y-auto">
                                    {detail.tasks.slice(0, 12).map((t) => {
                                      const tm = taskStatusMeta(t.status);
                                      const boundMs = detail.milestones.find(
                                        (m) => m.id === t.milestoneId,
                                      );
                                      return (
                                        <div
                                          key={t.id}
                                          className="flex items-center justify-between gap-2 rounded-lg bg-white px-2.5 py-1.5 text-[11px]"
                                        >
                                          <div className="flex min-w-0 items-center gap-1.5">
                                            <span
                                              className={cn(
                                                "shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium",
                                                tm.cls,
                                              )}
                                            >
                                              {tm.label}
                                            </span>
                                            <span className="truncate font-medium text-slate-700">
                                              {t.title}
                                            </span>
                                          </div>
                                          {boundMs ? (
                                            <span className="shrink-0 rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500">
                                              M{boundMs.seq}
                                            </span>
                                          ) : null}
                                        </div>
                                      );
                                    })}
                                  </div>
                                )}
                              </div>

                              {/* 目标级 L1 权威事实与待裁决冲突摘要 */}
                              {((detail.canonicalFacts?.length ?? 0) > 0 ||
                                (detail.openConflicts?.length ?? 0) > 0) ? (
                                <div className="rounded-lg border border-slate-200/80 bg-white px-2.5 py-2">
                                  <div className="mb-1 flex flex-wrap items-center justify-between gap-2 text-[11px] font-semibold text-slate-700">
                                    <span>
                                      跨阶段权威口径（L1 事实 {detail.canonicalFacts?.length ?? 0} 条）
                                    </span>
                                    {(detail.openConflicts?.length ?? 0) > 0 ? (
                                      <span className="rounded-full bg-rose-50 px-2 py-0.5 text-[10px] font-semibold text-rose-700 ring-1 ring-rose-200">
                                        待裁决冲突 {detail.openConflicts?.length ?? 0} 条
                                      </span>
                                    ) : null}
                                  </div>
                                  {(detail.canonicalFacts?.length ?? 0) > 0 ? (
                                    <div className="space-y-1">
                                      {(detail.canonicalFacts ?? []).slice(0, 5).map((f) => (
                                        <div
                                          key={f.id}
                                          className="flex items-center justify-between gap-2 text-[10.5px] text-slate-600"
                                        >
                                          <span className="truncate">
                                            <strong className="text-slate-800">{f.subjectKey}</strong> · {f.predicate}：{f.factValue}
                                          </span>
                                          <span className="shrink-0 font-mono text-[10px] text-slate-400">
                                            v{f.version}
                                          </span>
                                        </div>
                                      ))}
                                    </div>
                                  ) : null}
                                </div>
                              ) : null}

                              {/* 近期目标事件时间线 */}
                              <div>
                                <div className="mb-1 flex items-center gap-1 text-[11px] font-semibold text-slate-700">
                                  <Activity size={11} className="text-indigo-500" />
                                  近期目标事件 ({detail.recentEvents.length})
                                </div>
                                {detail.recentEvents.length === 0 ? (
                                  <p className="rounded-lg bg-white px-2.5 py-1.5 text-[11px] text-slate-400">
                                    暂无目标事件记录。
                                  </p>
                                ) : (
                                  <div className="max-h-32 space-y-1 overflow-y-auto">
                                    {detail.recentEvents.slice(0, 10).map((ev) => {
                                      const fe = formatGoalEvent(ev);
                                      return (
                                        <div
                                          key={ev.id}
                                          className="flex items-center justify-between gap-2 rounded-lg bg-white px-2.5 py-1.5 text-[10.5px]"
                                        >
                                          <div className="flex min-w-0 items-center gap-1.5">
                                            <span
                                              className={cn(
                                                "shrink-0 rounded px-1.5 py-0.5 font-medium",
                                                fe.tone,
                                              )}
                                            >
                                              {fe.label}
                                            </span>
                                            {fe.detail ? (
                                              <span className="truncate text-slate-600">
                                                {fe.detail}
                                              </span>
                                            ) : null}
                                          </div>
                                          <span className="shrink-0 text-[10px] text-slate-400">
                                            {ev.createdAt.slice(5, 16)}
                                          </span>
                                        </div>
                                      );
                                    })}
                                  </div>
                                )}
                              </div>
                            </>
                          ) : null}
                        </div>
                      ) : null}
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

      {modalOpen && !editingGoal && (
        <NewGoalModal groups={groups} employees={employees}
          onClose={() => setModalOpen(false)}
          onCreated={() => {
            setModalOpen(false);
            notify("已生成分工草案，请到长期目标核对并批准", "success");
            void loadAll();
          }}
        />
      )}
      <Modal
        open={modalOpen && !!editingGoal}
        onClose={() => setModalOpen(false)}
        title={`编辑长期目标 · ${editingGoal?.title}`}
        description="修改目标范围或预算需重新审批。已计入的用量会保留。"
        width="max-w-xl"
        footer={
          <>
            <SecondaryButton onClick={() => setModalOpen(false)}>取消</SecondaryButton>
            <PrimaryButton onClick={() => void handleSaveGoal()} disabled={savingGoal}>
              {savingGoal ? "保存中…" : "保存目标"}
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
                  const nextOwner = enabledEmployees.find(emp =>
                    grp && (!grp.memberIds.length || grp.memberIds.includes(emp.id)))?.id ?? "";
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
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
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

              </select>
            </Field>
            <Field label="规划阶段" hint="选「先规划待审批」会先产出里程碑再等你批准">
              <select
                value={form.planningPhase}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    planningPhase: e.target.value as GoalPlanningPhase,
                  }))
                }
                className={inputClass}
              >
                <option value="planning">规划拆解中（先拆解计划，提交审批）</option>
                <option value="awaiting_approval">待审批计划（暂停自动执行）</option>
                {editingGoal?.planningPhase === "executing" && <option value="executing">执行推进中</option>}
                {editingGoal?.planningPhase === "verifying" && <option value="verifying">待整体验收</option>}

              </select>
            </Field>
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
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
          {editingGoal && editingGoal.totalTokenBudget == null && (
            <section className="space-y-2 rounded-xl border border-indigo-100 bg-indigo-50/50 p-3 text-xs leading-5 text-slate-600">
              <p>本目标已记账 {(editingGoal.totalTokensUsed ?? 0).toLocaleString()} Token。切换后保留累计消耗、原分工和工作单，取消两项日上限。保存后需重新批准，不自动切回日预算。</p>
              {conversion?.key === conversionKey ? (
                <>
                  <BudgetEstimate plan={conversion.plan} />
                  {form.totalTokenBudget == null ? (
                    <SecondaryButton onClick={() => setForm(p => ({ ...p, totalTokenBudget: conversion.plan.totalTokenBudget }))}>
                      改用建议总预算
                    </SecondaryButton>
                  ) : (
                    <SecondaryButton onClick={() => setForm(p => ({ ...p, totalTokenBudget: undefined }))}>
                      取消本次切换
                    </SecondaryButton>
                  )}
                </>
              ) : form.totalTokenBudget != null ? (
                <SecondaryButton onClick={() => setForm(p => ({ ...p, totalTokenBudget: undefined }))}>
                  取消本次切换
                </SecondaryButton>
              ) : (
                <SecondaryButton onClick={() => void estimateConversion()} disabled={estimating}>
                  {estimating ? "估算中…" : "估算全程预算"}
                </SecondaryButton>
              )}
            </section>
          )}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="单轮最大 @ 跳数" hint="建议 2~4">
              <input
                type="number"
                min={1}
                max={8}
                value={form.maxHops}
                onChange={(e) => setForm((p) => ({ ...p, maxHops: Number(e.target.value) || 3 }))}
                className={inputClass}
              />
            </Field>
            {form.totalTokenBudget != null ? (
              <Field label="目标总预算（Token）" hint={`已用 ${(editingGoal?.totalTokensUsed ?? 0).toLocaleString()}`}>
                <input type="number" min={1} className={inputClass} value={form.totalTokenBudget || ""}
                  onChange={e => setForm(p => ({ ...p, totalTokenBudget: Number(e.target.value) }))} />
              </Field>
            ) : (<>
            <Field label="每日协作轮次上限" hint="建议 6~15">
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
            <Field label="每日 Token 预算" hint="0 表示不限制">
              <input
                type="number"
                min={0}
                step={10000}
                value={form.dailyTokenBudget}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    dailyTokenBudget: Math.max(0, Number(e.target.value) || 0),
                  }))
                }
                className={inputClass}
              />
            </Field>
            </>)}
            <Field label="停滞告警阈值（分钟）" hint="默认 120，填 0 关闭告警，启用时最少 5 分钟">
              <input
                type="number"
                min={0}
                max={1440}
                value={form.stallTimeoutMinutes}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    stallTimeoutMinutes: Math.max(0, Number(e.target.value)),
                  }))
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

      {/* 新增 / 编辑里程碑弹窗 */}
      <Modal
        open={Boolean(msModalGoalId)}
        onClose={() => {
          setMsModalGoalId(null);
          setEditingMs(null);
        }}
        title={editingMs ? `编辑里程碑 · M${editingMs.seq}` : "添加阶段里程碑"}
        description="为长期目标拆分可验证的阶段里程碑；设置 verify_cmd 后，该阶段任务全部完成时调度器将自动验收"
        width="max-w-lg"
        footer={
          <>
            <SecondaryButton
              onClick={() => {
                setMsModalGoalId(null);
                setEditingMs(null);
              }}
            >
              取消
            </SecondaryButton>
            <PrimaryButton onClick={() => void handleSaveMilestone()} disabled={savingMs || msForm.status === "verifying" || msForm.status === "completed"}>
              {savingMs ? "保存中…" : editingMs ? "保存里程碑" : "添加里程碑"}
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-3.5">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <Field label="序号">
              <input
                type="number"
                min={1}
                value={msForm.seq}
                onChange={(e) => setMsForm((p) => ({ ...p, seq: Number(e.target.value) || 1 }))}
                className={inputClass}
              />
            </Field>
            <div className="sm:col-span-2">
              <Field label="里程碑状态">
                <select
                  value={msForm.status}
                  onChange={(e) =>
                    setMsForm((p) => ({
                      ...p,
                      status: e.target.value as
                        | "pending"
                        | "in_progress"
                        | "verifying"
                        | "completed"
                        | "blocked",
                    }))
                  }
                  className={inputClass}
                >
                  <option value="pending">待启动 (pending)</option>
                  <option value="in_progress">进行中 (in_progress)</option>
                  {msForm.status === "verifying" && <option disabled value="verifying">验收中，请先选择可编辑状态</option>}
                  {msForm.status === "completed" && <option disabled value="completed">已完成，修改需重新选择状态并审批</option>}
                  <option value="blocked">已阻塞 (blocked)</option>
                </select>
              </Field>
            </div>
          </div>
          <Field label="里程碑标题">
            <input
              value={msForm.title}
              onChange={(e) => setMsForm((p) => ({ ...p, title: e.target.value }))}
              placeholder="例如：完成核心接口开发与单元测试"
              className={inputClass}
            />
          </Field>
          <Field label="说明（可选）">
            <textarea
              rows={2}
              value={msForm.description}
              onChange={(e) => setMsForm((p) => ({ ...p, description: e.target.value }))}
              placeholder="描述本阶段交付内容与边界"
              className={inputClass}
            />
          </Field>
          <Field label="验收标准（可选）">
            <input
              value={msForm.acceptanceCriteria}
              onChange={(e) => setMsForm((p) => ({ ...p, acceptanceCriteria: e.target.value }))}
              placeholder="例如：新增接口单测全部通过且无 clippy 警告"
              className={inputClass}
            />
          </Field>
          <Field label="自动验收命令 verify_cmd（可选）" hint="该里程碑绑定任务全部完成后自动在工作目录执行">
            <input
              value={msForm.verifyCmd}
              onChange={(e) => setMsForm((p) => ({ ...p, verifyCmd: e.target.value }))}
              placeholder="例如：cargo test --lib && npm run build"
              className={cn(inputClass, "font-mono text-xs")}
            />
          </Field>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="阶段负责人（可选）" hint="按阶段分工选择">
              <select
                value={msForm.ownerEmployeeId}
                onChange={(e) => setMsForm((p) => ({ ...p, ownerEmployeeId: e.target.value,
                  reviewerEmployeeId: p.reviewerEmployeeId === e.target.value ? "" : p.reviewerEmployeeId }))}
                className={inputClass}
              >
                <option value="">自动匹配</option>
                {milestoneMembers.map((emp) => (
                    <option key={emp.id} value={emp.id}>
                      {emp.name} (@{emp.handle}){emp.role ? ` · ${emp.role}` : ""}
                    </option>
                  ))}
              </select>
            </Field>
            <Field label="独立审核员（可选）" hint="用于两阶段语义验收">
              <select
                value={msForm.reviewerEmployeeId}
                onChange={(e) =>
                  setMsForm((p) => ({
                    ...p,
                    reviewerEmployeeId: e.target.value,
                    requireReview: e.target.value ? true : p.requireReview,
                  }))
                }
                className={inputClass}
              >
                <option value="">不指定（开启复核时自动选审核岗）</option>
                {milestoneMembers
                  .filter(e => e.id !== msForm.ownerEmployeeId)
                  .map((emp) => (
                    <option key={emp.id} value={emp.id}>
                      {emp.name} (@{emp.handle}){emp.role ? ` · ${emp.role}` : ""}
                    </option>
                  ))}
              </select>
            </Field>
          </div>
          <label className="flex cursor-pointer items-center gap-2 rounded-lg border border-slate-200 bg-slate-50 px-3 py-2 text-xs text-slate-700">
            <input
              type="checkbox"
              checked={msForm.requireReview}
              onChange={(e) => setMsForm((p) => ({ ...p, requireReview: e.target.checked }))}
              className="h-3.5 w-3.5 rounded border-slate-300 text-indigo-600"
            />
            <span>
              开启里程碑独立语义验收（绑定任务与脚本门禁通过后自动派发审核任务，审核通过才冻结基线并推进下一阶段）
            </span>
          </label>
        </div>
      </Modal>
    </div>
  );
}
