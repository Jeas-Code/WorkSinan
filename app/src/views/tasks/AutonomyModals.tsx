import { GoalDeliveriesButton } from "../goals/GoalDeliveriesButton";
import { canHoldStandup, standupHint } from "../goals/goalPolicy";
import { Fragment, useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  Brain,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Copy,
  GitBranch,
  Lightbulb,
  Loader2,
  MessageSquare,
  MessageSquareMore,
  Pencil,
  Play,
  Plus,
  Radar,
  Sparkles,
  Target,
  Trash2,
  X,
} from "lucide-react";
import { api } from "../../lib/api";
import { projectsApi, type Project } from "../../lib/projects";
import { useConfirm } from "../../lib/confirm";
import { useTauriEvent } from "../../lib/useTauriEvent";
import type {
  Bootstrap,
  DailyDigest,
  DigitalEmployee,
  PlaybookInputVar,
  PlaybookItem,
  PlaybookStep,
  ProactiveInsight,
  SopDistillDraft,
  TaskItem,
  ToastTone,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import {
  normalizePlaybookDraftSteps,
  normalizePlaybookInputVars,
  parsePlaybookLines,
  reorderPlaybookSteps,
} from "./autonomyHelpers";
import type { DraftPlaybookStep } from "./autonomyHelpers";
import {
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  textareaClass,
  Toggle,
} from "../../components/ui";

const INSIGHT_KIND_LABELS: Record<string, string> = {
  missing_todo: "会议遗漏",
  task_optimize: "任务优化",
  tool_routing: "工具路由",
  playbook_suggest: "流程沉淀",
  playbook_sop_proposal: "SOP 提案",
  knowledge_conflict: "知识治理",
  work_rhythm: "节奏复盘",
};

const SOURCE_KIND_LABELS: Record<string, string> = {
  task: "单任务提炼",
  pipeline_batch: "流水线提炼",
  chat_group: "群聊提炼",
  mcp_proposal: "员工提案",
  manual: "手动编排",
};

const INSIGHT_ACTION_LABELS: Record<string, string> = {
  create_task: "一键建待办",
  create_trigger: "一键建触发器",
  create_playbook: "一键沉淀流水线",
  update_memory: "写入记忆",
  none: "采纳",
};

export function DailyDigestBanner({
  refreshSignal,
  onSelectClarification,
  onOpenReviewFilter,
  onOpenAdvisor,
  onOpenGoals,
  onOpenGroup,
  onTasksMutated,
  notify,
}: {
  refreshSignal: number;
  onSelectClarification: (taskId: string) => void;
  onOpenReviewFilter: () => void;
  onOpenAdvisor: () => void;
  onOpenGoals?: () => void;
  onOpenGroup?: (groupId: string) => void;
  onTasksMutated: () => void;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [digest, setDigest] = useState<DailyDigest | null>(null);
  const [insights, setInsights] = useState<ProactiveInsight[]>([]);
  const [pendingMemories, setPendingMemories] = useState(0);
  const [collapsed, setCollapsed] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [reflecting, setReflecting] = useState(false);
  const [runningGoalId, setRunningGoalId] = useState<string | null>(null);
  const [busyInsightId, setBusyInsightId] = useState("");
  const [dismissTargetId, setDismissTargetId] = useState<string | null>(null);
  const [dismissFeedback, setDismissFeedback] = useState("");

  const load = useCallback(async () => {
    try {
      const [d, ins, mems] = await Promise.all([
        api.getDailyDigest(),
        api.listInsights("new", 5),
        api.listMemoryItems(null, "pending_confirm", 30),
      ]);
      setDigest(d);
      setInsights(ins);
      setPendingMemories(mems.length);
    } catch {
      // 简报加载失败不阻断任务工作台
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, refreshSignal]);

  useTauriEvent("goals-changed", () => {
    void load();
  });

  const handleRunGoalHeartbeat = async (goalId: string, title: string) => {
    setRunningGoalId(goalId);
    try {
      await api.runGoalHeartbeatNow(goalId);
      notify(`已发起「${title}」站会，AI 团队正在群内自主协同`, "success");
      await load();
    } catch (error) {
      notify(`发起站会失败：${errText(error)}`, "error");
    } finally {
      setRunningGoalId(null);
    }
  };

  const handleScan = async () => {
    setScanning(true);
    try {
      const res = await api.runAdvisorScan();
      notify(res.summary, res.insightsCreated > 0 ? "success" : "info");
      await load();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setScanning(false);
    }
  };

  const handleAiReflect = async () => {
    setReflecting(true);
    try {
      const cloudCfg = await api.getCloudLlmConfig();
      if (cloudCfg.configured) {
        const res = await api.runCloudReflection();
        notify(res.summary, "success");
        await load();
      } else {
        const task = await api.triggerAiReflection(null);
        notify(`未配置云端模型，已改为创建本机 CLI 复盘任务「${task.title}」`, "info");
        onTasksMutated();
        await load();
      }
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setReflecting(false);
    }
  };

  const handleAcceptInsight = async (item: ProactiveInsight) => {
    setBusyInsightId(item.id);
    try {
      const res = await api.resolveInsight(item.id, "accept");
      notify(res.message, "success");
      if (res.createdTaskId) {
        onTasksMutated();
      }
      await load();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyInsightId("");
    }
  };

  const handleDismissInsight = async (id: string) => {
    setBusyInsightId(id);
    try {
      const res = await api.resolveInsight(id, "dismiss", dismissFeedback.trim() || null);
      notify(res.message, "info");
      setDismissTargetId(null);
      setDismissFeedback("");
      await load();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyInsightId("");
    }
  };

  if (!digest) return null;
  const clarificationItems = digest.waitingAction.filter(
    (item) => Boolean(item.clarificationQuestion),
  );

  return (
    <div className="rounded-2xl border border-indigo-200/80 bg-gradient-to-r from-indigo-50/70 via-white to-slate-50/70 px-4 py-3 shadow-sm dark:border-indigo-500/30 dark:from-indigo-950/60 dark:via-slate-900 dark:to-slate-900/90">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2.5 text-xs">
          <span className="inline-flex items-center gap-1.5 font-semibold text-indigo-700">
            <Sparkles size={14} /> 司南主动简报
          </span>
          <span className="inline-flex items-center gap-1 text-emerald-700">
            <CheckCircle2 size={12} /> 24h 完成 {digest.completed24h.length}
          </span>
          {digest.waitingAction.length > 0 ? (
            <button
              type="button"
              onClick={onOpenReviewFilter}
              className="rounded-md bg-violet-100 px-2 py-0.5 text-[11px] font-medium text-violet-700 hover:bg-violet-200/70"
            >
              待你拍板 {digest.waitingAction.length}
            </button>
          ) : null}
          {clarificationItems.length > 0 ? (
            <span className="inline-flex items-center gap-1 rounded-md bg-amber-100 px-2 py-0.5 text-[11px] font-medium text-amber-800">
              <MessageSquareMore size={11} /> AI 提问 {clarificationItems.length}
            </span>
          ) : null}
          {insights.length > 0 ? (
            <span className="inline-flex items-center gap-1 rounded-md bg-indigo-100 px-2 py-0.5 text-[11px] font-medium text-indigo-700">
              <Lightbulb size={11} /> 优化建议 {insights.length}
            </span>
          ) : null}
          {digest.activeGoals > 0 ? (
            <button
              type="button"
              onClick={onOpenGoals}
              className="inline-flex items-center gap-1 rounded-md bg-emerald-100/80 px-2 py-0.5 text-[11px] font-medium text-emerald-800 hover:bg-emerald-200/70"
            >
              <Target size={11} /> 长期目标 {digest.activeGoals}
              {digest.nextGoalHeartbeatAt
                ? `（下次 ${digest.nextGoalHeartbeatAt.slice(5, 16)}）`
                : ""}
            </button>
          ) : null}
          {digest.goalsNeedingHuman > 0 ? (
            <button
              type="button"
              onClick={onOpenGoals}
              className="inline-flex items-center gap-1 rounded-md bg-amber-100 px-2 py-0.5 text-[11px] font-medium text-amber-800 hover:bg-amber-200/80"
            >
              <AlertTriangle size={11} /> 目标待确认 {digest.goalsNeedingHuman}
            </button>
          ) : null}
          {digest.activeTriggers > 0 ? (
            <span className="inline-flex items-center gap-1 text-[11px] text-slate-500">
              <Clock size={11} /> 触发器 {digest.activeTriggers}
              {digest.nextTriggerAt ? `（${digest.nextTriggerAt.slice(5, 16)}）` : ""}
            </span>
          ) : null}
          {digest.quotaAlerts.length > 0 ? (
            <span className="inline-flex items-center gap-1 text-[11px] text-rose-600">
              <AlertTriangle size={11} /> 额度提醒 {digest.quotaAlerts.length}
            </span>
          ) : null}
        </div>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={() => void handleScan()}
            disabled={scanning}
            title="运行零 Token 本地规则探针，扫描会议遗漏待办、停滞任务与重复模式"
            className="inline-flex items-center gap-1 rounded-lg border border-indigo-200 bg-white px-2 py-1 text-[11px] font-medium text-indigo-700 transition hover:bg-indigo-50 disabled:opacity-50"
          >
            {scanning ? <Loader2 size={11} className="animate-spin" /> : <Radar size={11} />}
            立即体检
          </button>
          <button
            type="button"
            onClick={() => void handleAiReflect()}
            disabled={reflecting}
            title="创建增量 AI 认知复盘任务，深度分析近期会议与待办并提出优化建议"
            className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-white px-2 py-1 text-[11px] font-medium text-slate-700 transition hover:bg-slate-50 disabled:opacity-50"
          >
            {reflecting ? <Loader2 size={11} className="animate-spin" /> : <Sparkles size={11} />}
            AI 复盘
          </button>
          <button
            type="button"
            onClick={onOpenAdvisor}
            className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-white px-2 py-1 text-[11px] font-medium text-slate-700 transition hover:bg-slate-50"
          >
            <Brain size={11} />
            成长与记忆
            {pendingMemories > 0 ? (
              <span className="rounded-full bg-amber-100 px-1.5 text-[10px] font-semibold text-amber-800">
                {pendingMemories}
              </span>
            ) : null}
          </button>
          <button
            type="button"
            onClick={() => setCollapsed((v) => !v)}
            className="rounded-md p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-600"
            title={collapsed ? "展开简报" : "收起简报"}
          >
            {collapsed ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
          </button>
        </div>
      </div>

      {!collapsed ? (
        <div className="mt-2.5 space-y-2.5 border-t border-indigo-100 pt-2.5 text-[11.5px]">
          {insights.length > 0 ? (
            <div className="space-y-1.5">
              <p className="font-medium text-indigo-800">司南主动优化建议</p>
              <div className="grid gap-2 md:grid-cols-2">
                {insights.map((item) => {
                  const busy = busyInsightId === item.id;
                  const isDismissing = dismissTargetId === item.id;
                  return (
                    <div
                      key={item.id}
                      className={cn(
                        "rounded-xl border bg-white/95 p-2.5 shadow-sm",
                        item.severity === "high"
                          ? "border-rose-200"
                          : item.severity === "warn"
                            ? "border-amber-200"
                            : "border-indigo-100",
                      )}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span
                              className={cn(
                                "rounded px-1.5 py-0.5 text-[10px] font-medium",
                                item.severity === "high"
                                  ? "bg-rose-100 text-rose-700"
                                  : item.severity === "warn"
                                    ? "bg-amber-100 text-amber-800"
                                    : "bg-indigo-50 text-indigo-700",
                              )}
                            >
                              {INSIGHT_KIND_LABELS[item.kind] ?? "工作洞察"}
                            </span>
                            <span className="font-semibold text-slate-800">{item.title}</span>
                          </div>
                          <p className="leading-4 text-slate-600">{item.rationale}</p>
                          {item.evidence.length > 0 ? (
                            <p className="truncate text-[10px] text-slate-400">
                              依据：{item.evidence.map((e) => e.label).join("、")}
                            </p>
                          ) : null}
                        </div>
                        <div className="flex shrink-0 items-center gap-1">
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => void handleAcceptInsight(item)}
                            className="inline-flex items-center gap-1 rounded-md bg-indigo-600 px-2 py-1 text-[10.5px] font-medium text-white hover:bg-indigo-700 disabled:opacity-50"
                          >
                            {busy ? (
                              <Loader2 size={10} className="animate-spin" />
                            ) : (
                              <Check size={10} />
                            )}
                            {INSIGHT_ACTION_LABELS[item.actionType] ?? "采纳"}
                          </button>
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => {
                              setDismissTargetId(isDismissing ? null : item.id);
                              setDismissFeedback("");
                            }}
                            title="忽略并告诉司南原因（用于自我优化）"
                            className="rounded-md p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-600"
                          >
                            <X size={12} />
                          </button>
                        </div>
                      </div>
                      {isDismissing ? (
                        <div className="mt-2 flex items-center gap-1.5 border-t border-slate-100 pt-2">
                          <input
                            value={dismissFeedback}
                            onChange={(e) => setDismissFeedback(e.target.value)}
                            placeholder="可选：为什么忽略？（如 已线下处理 / 不重要）"
                            className={cn(inputClass, "h-7 py-1 text-[11px]")}
                            onKeyDown={(e) => {
                              if (e.key === "Enter") void handleDismissInsight(item.id);
                            }}
                          />
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => void handleDismissInsight(item.id)}
                            className="shrink-0 rounded-md bg-slate-800 px-2 py-1 text-[10.5px] font-medium text-white hover:bg-slate-900"
                          >
                            确认忽略
                          </button>
                        </div>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            </div>
          ) : null}

          <div className="grid gap-2 md:grid-cols-2">
            {clarificationItems.length > 0 ? (
              <div className="space-y-1">
                <p className="font-medium text-amber-800">需要你回复的 AI 提问</p>
                {clarificationItems.map((item) => (
                  <div
                    key={item.id}
                    className="flex items-center justify-between gap-2 rounded-lg bg-amber-50/90 px-2.5 py-1.5"
                  >
                    <span className="truncate text-amber-900">
                      「{item.title}」：{item.clarificationQuestion}
                    </span>
                    <button
                      type="button"
                      onClick={() => onSelectClarification(item.id)}
                      className="shrink-0 rounded bg-amber-600 px-2 py-0.5 text-[10.5px] font-medium text-white hover:bg-amber-700"
                    >
                      回复
                    </button>
                  </div>
                ))}
              </div>
            ) : null}

            {digest.completed24h.length > 0 ? (
              <div className="space-y-1">
                <p className="font-medium text-slate-700">最近 24 小时交付成果</p>
                {digest.completed24h.slice(0, 3).map((item) => (
                  <p key={item.id} className="truncate text-slate-500">
                    · <span className="text-slate-700">{item.title}</span>
                    {item.summary ? ` — ${item.summary}` : ""}
                  </p>
                ))}
              </div>
            ) : null}

            {digest.goalHighlights.length > 0 ? (
              <div className="space-y-1.5 md:col-span-2">
                <div className="flex items-center justify-between">
                  <p className="flex items-center gap-1 font-medium text-indigo-800">
                    <Target size={12} /> 长期目标与每日站会进展
                  </p>
                  {onOpenGoals ? (
                    <button
                      type="button"
                      onClick={onOpenGoals}
                      className="text-[11px] font-medium text-indigo-600 hover:underline"
                    >
                      查看全部目标 →
                    </button>
                  ) : null}
                </div>
                <div className="grid gap-2 md:grid-cols-2">
                  {digest.goalHighlights.slice(0, 4).map((goal) => (
                    <div
                      key={goal.id}
                      className={cn(
                        "rounded-xl border bg-white/95 p-2.5 shadow-xs",
                        goal.needsHuman ? "border-amber-300 bg-amber-50/40" : "border-indigo-100",
                      )}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="truncate font-semibold text-slate-800">
                              {goal.title}
                            </span>
                            {goal.needsHuman ? (
                              <span className="rounded bg-amber-100 px-1.5 py-0.5 text-[10px] font-medium text-amber-800">
                                待你确认
                              </span>
                            ) : null}
                          </div>
                          <p className="mt-0.5 text-[10.5px] text-slate-500">
                            {goal.groupName} · {goal.ownerName} · {goal.totalTokenBudget != null
                              ? `全程 ${(goal.totalTokensUsed ?? 0).toLocaleString()}/${goal.totalTokenBudget.toLocaleString()} Token`
                              : `今日 ${goal.turnsUsedToday}/${goal.dailyTurnBudget} 轮`}
                          </p>
                        </div>
                        <div className="flex shrink-0 items-center gap-1">
                          {goal.status === "completed" && (
                            <GoalDeliveriesButton goal={goal} className="bg-indigo-600 px-2 py-1 text-[10px] text-white hover:bg-indigo-700" />
                          )}
                          {canHoldStandup(goal) && (
                            <button
                              title={standupHint}
                              type="button"
                              disabled={runningGoalId === goal.id}
                              onClick={() => void handleRunGoalHeartbeat(goal.id, goal.title)}
                              className="inline-flex items-center gap-0.5 rounded-md bg-indigo-600 px-2 py-1 text-[10px] font-medium text-white hover:bg-indigo-700 disabled:opacity-50"
                            >
                              {runningGoalId === goal.id ? (
                                <Loader2 size={10} className="animate-spin" />
                              ) : (
                                <Play size={10} />
                              )}
                              站会
                            </button>
                          )}
                          {onOpenGroup ? (
                            <button
                              type="button"
                              onClick={() => onOpenGroup(goal.groupId)}
                              className="inline-flex items-center gap-0.5 rounded-md border border-slate-200 bg-white px-2 py-1 text-[10px] font-medium text-slate-600 hover:border-indigo-300 hover:text-indigo-600"
                            >
                              <MessageSquare size={10} /> 群聊
                            </button>
                          ) : null}
                        </div>
                      </div>
                      {goal.currentState ? (
                        <p className="mt-1.5 line-clamp-2 whitespace-pre-wrap text-[10.5px] leading-4 text-slate-600">
                          {goal.currentState}
                        </p>
                      ) : null}
                    </div>
                  ))}
                </div>
              </div>
            ) : null}

            {digest.quotaAlerts.length > 0 ? (
              <div className="space-y-1">
                <p className="font-medium text-rose-700">工具额度提醒</p>
                {digest.quotaAlerts.map((alert) => (
                  <p key={alert.toolKey} className="truncate text-rose-600">
                    · {alert.toolName}：{alert.message}
                  </p>
                ))}
              </div>
            ) : null}
          </div>
        </div>
      ) : null}
    </div>
  );
}

function emptyDraftStep(index: number): DraftPlaybookStep {
  return {
    title: `步骤 ${index + 1}`,
    role: "",
    promptTemplate: "",
    autoApprove: index === 0,
    verifyCmd: "",
    assignedTool: "",
    employeeId: "",
    checklistText: "",
    antiPatternsText: "",
  };
}

function toDraftSteps(steps: PlaybookStep[]): DraftPlaybookStep[] {
  if (steps.length === 0) return [emptyDraftStep(0), emptyDraftStep(1)];
  return steps.map((s) => ({
    title: s.title,
    role: s.role ?? "",
    promptTemplate: s.promptTemplate ?? "",
    autoApprove: Boolean(s.autoApprove),
    verifyCmd: s.verifyCmd ?? "",
    assignedTool: s.assignedTool ?? "",
    employeeId: s.employeeId ?? "",
    checklistText: (s.checklist ?? []).join("\n"),
    antiPatternsText: (s.antiPatterns ?? []).join("\n"),
  }));
}

export function PlaybookModal({
  open,
  onClose,
  bootstrap,
  notify,
  onCreated,
  initialDraft,
}: {
  open: boolean;
  onClose: () => void;
  bootstrap?: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
  onCreated: () => void;
  initialDraft?: SopDistillDraft | null;
}) {
  const confirm = useConfirm();
  const [fallbackBootstrap, setFallbackBootstrap] = useState<Bootstrap | null>(null);
  const effectiveBootstrap = bootstrap ?? fallbackBootstrap;
  const [playbooks, setPlaybooks] = useState<PlaybookItem[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectId, setProjectId] = useState("");
  const project = projects.find(p => p.id === projectId);
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [selectedId, setSelectedId] = useState("code_fix_pipeline");
  const [topic, setTopic] = useState("");
  const [varValues, setVarValues] = useState<Record<string, string>>({});
  const [workDir, setWorkDir] = useState("");
  const [tool, setTool] = useState("");
  const [verifyCmd, setVerifyCmd] = useState("");
  const [autoRun, setAutoRun] = useState(true);
  const [submitting, setSubmitting] = useState(false);

  // 编排模式：新建 / 编辑 / 复制 / SOP 提炼保存
  const [mode, setMode] = useState<"run" | "edit">("run");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draftName, setDraftName] = useState("");
  const [draftDesc, setDraftDesc] = useState("");
  const [draftTagsText, setDraftTagsText] = useState("");
  const [draftInputVars, setDraftInputVars] = useState<PlaybookInputVar[]>([]);
  const [draftChecklistText, setDraftChecklistText] = useState("");
  const [draftAntiPatternsText, setDraftAntiPatternsText] = useState("");
  const [draftSourceKind, setDraftSourceKind] = useState<string | null>(null);
  const [draftSourceRefs, setDraftSourceRefs] = useState<string[]>([]);
  const [distillMeta, setDistillMeta] = useState<{
    mode: string;
    evidenceSummary: string;
    tokensUsed: number;
  } | null>(null);
  const [draftSteps, setDraftSteps] = useState<DraftPlaybookStep[]>([]);
  const [savingDraft, setSavingDraft] = useState(false);

  const cliTools = (effectiveBootstrap?.tools ?? []).filter((t) => t.mode === "cli");
  const selectedPlaybook = playbooks.find((p) => p.id === selectedId) ?? null;
  const extraInputVars = (selectedPlaybook?.inputVars ?? []).filter((v) => v.key !== "topic");

  const loadPlaybooks = useCallback(async (preferId?: string) => {
    try {
      const list = await api.listPlaybooks();
      setPlaybooks(list);
      if (preferId && list.some((p) => p.id === preferId)) {
        setSelectedId(preferId);
      } else if (list.length > 0) {
        setSelectedId((prev) => (list.some((p) => p.id === prev) ? prev : list[0].id));
      }
    } catch {
      // 忽略加载失败
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    if (initialDraft) {
      setEditingId(null);
      setDraftName(initialDraft.name);
      setDraftDesc(initialDraft.description);
      setDraftTagsText((initialDraft.tags ?? []).join(", "));
      setDraftInputVars(initialDraft.inputVars ?? []);
      setDraftChecklistText((initialDraft.checklist ?? []).join("\n"));
      setDraftAntiPatternsText((initialDraft.antiPatterns ?? []).join("\n"));
      setDraftSourceKind(initialDraft.sourceKind || null);
      setDraftSourceRefs(initialDraft.sourceRefs ?? []);
      setDistillMeta({
        mode: initialDraft.mode,
        evidenceSummary: initialDraft.evidenceSummary,
        tokensUsed: initialDraft.tokensUsed,
      });
      setDraftSteps(toDraftSteps(initialDraft.steps));
      setMode("edit");
    } else {
      setDistillMeta(null);
      setMode("run");
    }
    void loadPlaybooks();
    let active = true;
    if (!bootstrap) {
      api
        .getBootstrap()
        .then((b) => { if (active) setFallbackBootstrap(b); })
        .catch(() => {});
    }
    void projectsApi.list().then(items => {
      if (active) setProjects(items.filter(p => !p.archived));
    }).catch(e => { if (active) notify(errText(e), "error"); });
    api
      .listEmployees(true)
      .then(list => { if (active) setEmployees(list); })
      .catch(() => { if (active) setEmployees([]); });
    return () => { active = false; };
  }, [open, initialDraft, bootstrap, loadPlaybooks, notify]);

  useEffect(() => {
    const next: Record<string, string> = {};
    for (const v of selectedPlaybook?.inputVars ?? []) {
      if (v.key === "topic") continue;
      next[v.key] = v.defaultValue ?? "";
    }
    setVarValues(next);
  }, [selectedId, selectedPlaybook]);

  const openCreateEditor = () => {
    setEditingId(null);
    setDraftName("");
    setDraftDesc("");
    setDraftTagsText("");
    setDraftInputVars([{ key: "topic", label: "目标主题", defaultValue: null, required: true }]);
    setDraftChecklistText("");
    setDraftAntiPatternsText("");
    setDraftSourceKind("manual");
    setDraftSourceRefs([]);
    setDistillMeta(null);
    setDraftSteps([emptyDraftStep(0), emptyDraftStep(1)]);
    setMode("edit");
  };

  const openEditEditor = (pb: PlaybookItem, cloneAsNew = false) => {
    setEditingId(cloneAsNew ? null : pb.id);
    setDraftName(cloneAsNew ? `${pb.name}（自定义）` : pb.name);
    setDraftDesc(pb.description);
    setDraftTagsText((pb.tags ?? []).join(", "));
    setDraftInputVars(pb.inputVars ?? []);
    setDraftChecklistText((pb.checklist ?? []).join("\n"));
    setDraftAntiPatternsText((pb.antiPatterns ?? []).join("\n"));
    setDraftSourceKind(cloneAsNew ? "manual" : (pb.sourceKind ?? "manual"));
    setDraftSourceRefs(cloneAsNew ? [] : (pb.sourceRefs ?? []));
    setDistillMeta(null);
    setDraftSteps(toDraftSteps(pb.steps));
    setMode("edit");
  };

  const updateInputVar = (idx: number, patch: Partial<PlaybookInputVar>) => {
    setDraftInputVars((prev) =>
      prev.map((item, i) => (i === idx ? { ...item, ...patch } : item)),
    );
  };

  const addInputVar = () => {
    setDraftInputVars((prev) => [
      ...prev,
      { key: "", label: "", defaultValue: null, required: false },
    ]);
  };

  const removeInputVar = (idx: number) => {
    setDraftInputVars((prev) => prev.filter((_, i) => i !== idx));
  };

  const updateStep = (idx: number, patch: Partial<DraftPlaybookStep>) => {
    setDraftSteps((prev) =>
      prev.map((step, i) => (i === idx ? { ...step, ...patch } : step)),
    );
  };

  const moveStep = (idx: number, delta: -1 | 1) => {
    setDraftSteps((prev) => reorderPlaybookSteps(prev, idx, delta));
  };

  const removeStep = (idx: number) => {
    setDraftSteps((prev) => (prev.length <= 1 ? prev : prev.filter((_, i) => i !== idx)));
  };

  const addStep = () => {
    setDraftSteps((prev) => [...prev, emptyDraftStep(prev.length)]);
  };

  const handleSaveDraft = async () => {
    if (!draftName.trim()) {
      notify("请填写流水线名称", "error");
      return;
    }
    if (draftSteps.some(step => !step.title.trim())) {
      notify("有未命名步骤，请填写标题或移除该步骤。", "error");
      return;
    }
    const validSteps = normalizePlaybookDraftSteps(draftSteps);
    if (validSteps.length === 0) {
      notify("请至少保留 1 个填写了标题的子任务步骤", "error");
      return;
    }
    const tags = draftTagsText
      .split(/[,，\s]+/)
      .map((t) => t.trim())
      .filter(Boolean);
    setSavingDraft(true);
    try {
      const saved = await api.saveCustomPlaybook({
        id: editingId,
        name: draftName.trim(),
        description: draftDesc.trim(),
        steps: validSteps,
        tags,
        inputVars: normalizePlaybookInputVars(draftInputVars),
        checklist: parsePlaybookLines(draftChecklistText),
        antiPatterns: parsePlaybookLines(draftAntiPatternsText),
        sourceKind: draftSourceKind,
        sourceRefs: draftSourceRefs,
      });
      notify(editingId ? `已更新 SOP 流水线「${saved.name}」` : `已保存 SOP 流水线「${saved.name}」`, "success");
      await loadPlaybooks(saved.id);
      setDistillMeta(null);
      setMode("run");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingDraft(false);
    }
  };

  const handleDeleteCustom = async (pb: PlaybookItem) => {
    const ok = await confirm({
      title: "删除自定义流水线",
      message: `确定删除流水线模板「${pb.name}」吗？已生成的历史任务不受影响。`,
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteCustomPlaybook(pb.id);
      notify(`已删除流水线「${pb.name}」`, "success");
      await loadPlaybooks();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleRun = async () => {
    if (!topic.trim()) {
      notify("请填写流水线目标或主题", "error");
      return;
    }
    for (const v of extraInputVars) {
      if (v.required && !(varValues[v.key] ?? "").trim()) {
        notify(`请填写必填变量「${v.label || v.key}」`, "error");
        return;
      }
    }
    if (projectId && !project) {
      notify("原项目已失效，请重新选择。", "error");
      return;
    }
    const variables: Record<string, string> = {};
    for (const v of extraInputVars) {
      const val = (varValues[v.key] ?? "").trim();
      if (val) variables[v.key] = val;
    }
    setSubmitting(true);
    try {
      const tasks = await api.runPlaybook({
        projectId: projectId || null,
        playbookId: selectedId,
        topic: topic.trim(),
        workDir: workDir.trim() || null,
        assignedTool: tool || null,
        verifyCmd: verifyCmd.trim() || null,
        autoRun,
        variables: Object.keys(variables).length > 0 ? variables : null,
      });
      notify(`已创建 ${tasks.length} 个串联流水线任务`, "success");
      setTopic("");
      onCreated();
      onClose();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSubmitting(false);
    }
  };

  if (mode === "edit") {
    return (
      <Modal
        open={open}
        onClose={onClose}
        title={
          distillMeta
            ? "审校并保存反向提炼的 SOP"
            : editingId
              ? "编辑自定义 SOP 流水线"
              : "新建自定义 SOP 流水线"
        }
        description="配置输入变量、子任务步骤、验收清单与反例库，保存后可随时一键复用并自动传递上下文"
        width="max-w-3xl"
        footer={
          <>
            <SecondaryButton onClick={() => setMode("run")}>
              <ArrowLeft size={13} /> 返回模板列表
            </SecondaryButton>
            <PrimaryButton onClick={() => void handleSaveDraft()} disabled={savingDraft}>
              {savingDraft ? <Loader2 size={13} className="animate-spin" /> : <Check size={13} />}
              保存为 SOP 流水线
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-4">
          {distillMeta ? (
            <div className="rounded-xl border border-indigo-200 bg-indigo-50/70 px-3.5 py-2.5 text-xs text-indigo-900">
              <div className="flex flex-wrap items-center gap-2">
                <span className="inline-flex items-center gap-1 rounded-md bg-indigo-600 px-1.5 py-0.5 text-[10px] font-medium text-white">
                  <Sparkles size={10} />
                  {distillMeta.mode === "cloud_llm" ? "云端模型提炼" : "离线启发式提炼"}
                </span>
                {draftSourceKind ? (
                  <span className="rounded bg-white px-1.5 py-0.5 text-[10px] font-medium text-indigo-700 ring-1 ring-inset ring-indigo-200">
                    {SOURCE_KIND_LABELS[draftSourceKind] ?? draftSourceKind}
                  </span>
                ) : null}
                {distillMeta.tokensUsed > 0 ? (
                  <span className="text-[10.5px] text-indigo-600">
                    消耗 {distillMeta.tokensUsed.toLocaleString()} tokens
                  </span>
                ) : null}
              </div>
              {distillMeta.evidenceSummary ? (
                <p className="mt-1.5 text-[11px] leading-5 text-indigo-800">
                  {distillMeta.evidenceSummary}
                </p>
              ) : null}
            </div>
          ) : null}

          <div className="grid grid-cols-2 gap-3">
            <Field label="SOP / 流水线名称">
              <input
                autoFocus
                value={draftName}
                onChange={(e) => setDraftName(e.target.value)}
                placeholder="例如：需求分析 → 编码实现 → 联调验收"
                className={inputClass}
              />
            </Field>
            <Field label="默认标签（可选，逗号分隔）">
              <input
                value={draftTagsText}
                onChange={(e) => setDraftTagsText(e.target.value)}
                placeholder="例如：研发, SOP, 前端"
                className={inputClass}
              />
            </Field>
          </div>

          <Field label="适用场景与说明（可选）">
            <input
              value={draftDesc}
              onChange={(e) => setDraftDesc(e.target.value)}
              placeholder="简述适用范围与各阶段接力目标，方便后续快速识别"
              className={inputClass}
            />
          </Field>

          <div className="space-y-2 rounded-xl border border-slate-200 bg-slate-50/60 p-3">
            <div className="flex items-center justify-between">
              <div>
                <p className="text-xs font-semibold text-slate-800">
                  输入变量（{draftInputVars.length}）
                </p>
                <p className="text-[11px] text-slate-400">
                  可在提示词模板中用 <code className="rounded bg-white px-1">{"{变量key}"}</code> 引用，启动时自动渲染表单
                </p>
              </div>
              <SecondaryButton onClick={addInputVar} className="px-2 py-1 text-[11px]">
                <Plus size={12} /> 添加变量
              </SecondaryButton>
            </div>
            {draftInputVars.length > 0 ? (
              <div className="space-y-1.5">
                {draftInputVars.map((v, idx) => (
                  <div key={idx} className="grid grid-cols-12 items-center gap-2">
                    <input
                      value={v.key}
                      onChange={(e) => updateInputVar(idx, { key: e.target.value })}
                      placeholder="key 如 module"
                      className={cn(inputClass, "col-span-3 font-mono text-[11px]")}
                    />
                    <input
                      value={v.label}
                      onChange={(e) => updateInputVar(idx, { label: e.target.value })}
                      placeholder="展示名 如 目标模块"
                      className={cn(inputClass, "col-span-4 text-[11px]")}
                    />
                    <input
                      value={v.defaultValue ?? ""}
                      onChange={(e) =>
                        updateInputVar(idx, { defaultValue: e.target.value || null })
                      }
                      placeholder="默认值（可选）"
                      className={cn(inputClass, "col-span-3 text-[11px]")}
                    />
                    <label className="col-span-1 flex items-center justify-center gap-1 text-[11px] text-slate-600">
                      <input
                        type="checkbox"
                        checked={v.required}
                        onChange={(e) => updateInputVar(idx, { required: e.target.checked })}
                        className="rounded border-slate-300 text-indigo-600"
                      />
                      必填
                    </label>
                    <button
                      type="button"
                      onClick={() => removeInputVar(idx)}
                      title="移除变量"
                      className="col-span-1 flex justify-center rounded p-1 text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                    >
                      <Trash2 size={12} />
                    </button>
                  </div>
                ))}
              </div>
            ) : null}
          </div>

          <div className="grid grid-cols-2 gap-3">
            <Field label="全局验收清单（每行一条，自动注入各步提示词）">
              <textarea
                rows={3}
                value={draftChecklistText}
                onChange={(e) => setDraftChecklistText(e.target.value)}
                placeholder={"例如：\n所有新增逻辑均附带单元测试\n变更文档已同步更新"}
                className={textareaClass}
              />
            </Field>
            <Field label="全局反例库 / 避坑清单（每行一条，防止重复踩坑）">
              <textarea
                rows={3}
                value={draftAntiPatternsText}
                onChange={(e) => setDraftAntiPatternsText(e.target.value)}
                placeholder={"例如：\n不要跳过离线模式校验直接提交\n避免修改未授权的公共接口签名"}
                className={textareaClass}
              />
            </Field>
          </div>

          <div className="space-y-2.5">
            <div className="flex items-center justify-between">
              <div>
                <p className="text-xs font-semibold text-slate-800">
                  子任务编排（共 {draftSteps.length} 步，按顺序自动串联 depends_on）
                </p>
                <p className="text-[11px] text-slate-400">
                  标题和提示词中可用 <code className="rounded bg-slate-100 px-1">{"{"}topic{"}"}</code> 占位符自动替换启动时的目标主题
                </p>
              </div>
              <SecondaryButton onClick={addStep} className="px-2.5 py-1 text-xs">
                <Plus size={13} /> 添加子任务
              </SecondaryButton>
            </div>

            <div aria-label="依赖链预览" className="flex items-center gap-2 overflow-x-auto rounded-xl border border-slate-200 bg-slate-50 p-3">
              {draftSteps.map((step, i) => {
                const employee = employees.find(item => item.id === step.employeeId);
                return <Fragment key={i}>
                  {i > 0 && <ArrowRight size={14} className="shrink-0 text-slate-400" />}
                  <button type="button" onClick={() => document.getElementById(`ws-playbook-step-${i}`)?.focus()}
                    title="定位到阶段标题"
                    className="min-w-32 max-w-48 shrink-0 rounded-lg border border-indigo-100 bg-white p-2 text-left text-xs text-indigo-800">
                    <span className="block truncate font-semibold">{i + 1} · {step.title || "未命名"}</span>
                    <span className="mt-1 block truncate text-slate-500">
                      {employee?.name ?? (step.assignedTool || "自动路由")} · {step.autoApprove ? "自动验收" : "人工验收"}
                    </span>
                  </button>
                </Fragment>;
              })}
            </div>
            <div className="space-y-2.5">
              {draftSteps.map((step, idx) => (
                <div
                  key={idx}
                  className="space-y-2.5 rounded-xl border border-slate-200 bg-slate-50/70 p-3"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-indigo-700">
                      <span className="flex h-5 w-5 items-center justify-center rounded-full bg-indigo-600 text-[10px] font-bold text-white">
                        {idx + 1}
                      </span>
                      阶段 {idx + 1}
                      {idx > 0 ? (
                        <span className="rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] font-normal text-indigo-600">
                          依赖阶段 {idx} 结论
                        </span>
                      ) : null}
                    </span>
                    <div className="flex items-center gap-1">
                      <button
                        type="button"
                        disabled={idx === 0}
                        onClick={() => moveStep(idx, -1)}
                        title="上移"
                        className="rounded p-1 text-slate-500 hover:bg-slate-200/70 disabled:opacity-30"
                      >
                        <ArrowUp size={13} />
                      </button>
                      <button
                        type="button"
                        disabled={idx === draftSteps.length - 1}
                        onClick={() => moveStep(idx, 1)}
                        title="下移"
                        className="rounded p-1 text-slate-500 hover:bg-slate-200/70 disabled:opacity-30"
                      >
                        <ArrowDown size={13} />
                      </button>
                      <button
                        type="button"
                        disabled={draftSteps.length <= 1}
                        onClick={() => removeStep(idx)}
                        title="删除此步骤"
                        className="rounded p-1 text-rose-500 hover:bg-rose-50 disabled:opacity-30"
                      >
                        <Trash2 size={13} />
                      </button>
                    </div>
                  </div>

                  <div className="grid grid-cols-2 gap-2.5">
                    <Field label="子任务标题">
                      <input
                        id={`ws-playbook-step-${idx}`}
                        value={step.title}
                        onChange={(e) => updateStep(idx, { title: e.target.value })}
                        placeholder="例如：梳理方案与影响范围"
                        className={inputClass}
                      />
                    </Field>
                    <Field label="阶段职责（可选）">
                      <input
                        value={step.role}
                        onChange={(e) => updateStep(idx, { role: e.target.value })}
                        placeholder="例如：分析设计 / 编码实现 / 审查"
                        className={inputClass}
                      />
                    </Field>
                  </div>

                  <Field label="提示词模板（可选，留空自动按主题和阶段生成）">
                    <textarea
                      rows={2}
                      value={step.promptTemplate}
                      onChange={(e) => updateStep(idx, { promptTemplate: e.target.value })}
                      placeholder="例如：围绕「{topic}」阅读相关代码并输出改动方案到 RESULT.md"
                      className={textareaClass}
                    />
                  </Field>

                  <div className="grid grid-cols-2 gap-2.5">
                    <Field label="本步验收清单（可选，每行一条）">
                      <textarea
                        rows={2}
                        value={step.checklistText ?? ""}
                        onChange={(e) => updateStep(idx, { checklistText: e.target.value })}
                        placeholder="本阶段必须核对的要点"
                        className={textareaClass}
                      />
                    </Field>
                    <Field label="本步反例 / 避坑（可选，每行一条）">
                      <textarea
                        rows={2}
                        value={step.antiPatternsText ?? ""}
                        onChange={(e) => updateStep(idx, { antiPatternsText: e.target.value })}
                        placeholder="本阶段历史踩坑或禁止事项"
                        className={textareaClass}
                      />
                    </Field>
                  </div>

                  <div className="grid grid-cols-3 gap-2.5">
                    <Field label="指派数字员工（可选）">
                      <select
                        value={step.employeeId}
                        onChange={(e) => updateStep(idx, { employeeId: e.target.value })}
                        className={inputClass}
                      >
                        <option value="">不指定数字员工</option>
                        {employees.map((emp) => (
                          <option key={emp.id} value={emp.id}>
                            {emp.name}（@{emp.handle}）
                          </option>
                        ))}
                      </select>
                    </Field>
                    <Field label="指定 CLI 工具（留空跟随设置）">
                      <select
                        value={step.assignedTool}
                        onChange={(e) => updateStep(idx, { assignedTool: e.target.value })}
                        className={inputClass}
                      >
                        <option value="">跟随启动/员工设置</option>
                        {cliTools.map((t) => (
                          <option key={t.key} value={t.key}>
                            {t.name}
                          </option>
                        ))}
                      </select>
                    </Field>
                    <Field label="本步自动验收命令（可选）">
                      <input
                        value={step.verifyCmd}
                        onChange={(e) => updateStep(idx, { verifyCmd: e.target.value })}
                        placeholder="如 cargo test"
                        className={inputClass}
                      />
                    </Field>
                  </div>

                  <Toggle
                    checked={step.autoApprove}
                    onChange={(checked) => updateStep(idx, { autoApprove: checked })}
                    label="本步完成后自动流转「已完成」（无需人工审核即可接力下一步）"
                  />
                </div>
              ))}
            </div>

            <button
              type="button"
              onClick={addStep}
              className="flex w-full items-center justify-center gap-1.5 rounded-xl border border-dashed border-slate-300 py-2 text-xs font-medium text-slate-500 transition hover:border-indigo-400 hover:bg-indigo-50/40 hover:text-indigo-600"
            >
              <Plus size={14} /> 新增一个子任务步骤
            </button>
          </div>
        </div>
      </Modal>
    );
  }

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="一键拉起 Playbook 流水线"
      description="自动创建带前置依赖链（depends_on）的多阶段任务，上一步结论自动注入下一步上下文"
      width="max-w-2xl"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          <PrimaryButton onClick={() => void handleRun()} disabled={submitting}>
            {submitting ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <GitBranch size={13} />
            )}
            启动流水线
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-4">
        <div className="flex items-center justify-between">
          <span className="text-xs font-medium text-slate-600">
            选择流水线模板（{playbooks.length}）
          </span>
          <SecondaryButton onClick={openCreateEditor} className="px-2.5 py-1 text-xs">
            <Plus size={13} /> 新建自定义流水线
          </SecondaryButton>
        </div>

        <div className="grid gap-2">
          {playbooks.map((pb) => {
            const selected = selectedId === pb.id;
            const sourceLabel =
              pb.sourceKind && pb.sourceKind !== "manual"
                ? (SOURCE_KIND_LABELS[pb.sourceKind] ?? pb.sourceKind)
                : null;
            return (
              <div
                key={pb.id}
                onClick={() => setSelectedId(pb.id)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    setSelectedId(pb.id);
                  }
                }}
                className={cn(
                  "cursor-pointer rounded-xl border p-3 text-left transition",
                  selected
                    ? "border-indigo-500 bg-indigo-50/70"
                    : "border-slate-200 hover:bg-slate-50",
                )}
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-xs font-semibold text-slate-800">{pb.name}</span>
                      {pb.custom ? (
                        <span className="rounded bg-indigo-100 px-1.5 py-0.5 text-[10px] font-medium text-indigo-700">
                          自定义
                        </span>
                      ) : null}
                      {sourceLabel ? (
                        <span className="rounded bg-emerald-50 px-1.5 py-0.5 text-[10px] font-medium text-emerald-700 ring-1 ring-inset ring-emerald-200">
                          {sourceLabel}
                        </span>
                      ) : null}
                      {(pb.runCount ?? 0) > 0 ? (
                        <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-600">
                          复用 {pb.runCount} 次 · 通过 {pb.passCount ?? 0}
                        </span>
                      ) : null}
                      {(pb.checklist?.length ?? 0) > 0 ? (
                        <span className="rounded bg-sky-50 px-1.5 py-0.5 text-[10px] text-sky-700">
                          验收 {pb.checklist!.length} 项
                        </span>
                      ) : null}
                      {(pb.antiPatterns?.length ?? 0) > 0 ? (
                        <span className="rounded bg-amber-50 px-1.5 py-0.5 text-[10px] text-amber-700">
                          反例 {pb.antiPatterns!.length} 条
                        </span>
                      ) : null}
                    </div>
                    {pb.description ? (
                      <p className="mt-0.5 text-[11px] text-slate-500">{pb.description}</p>
                    ) : null}
                  </div>
                  <div
                    className="flex shrink-0 items-center gap-1"
                    onClick={(e) => e.stopPropagation()}
                  >
                    {pb.custom ? (
                      <>
                        <button
                          type="button"
                          onClick={() => openEditEditor(pb, false)}
                          title="编辑子任务编排"
                          className="inline-flex items-center gap-1 rounded-md px-1.5 py-1 text-[11px] text-slate-500 hover:bg-white hover:text-indigo-600"
                        >
                          <Pencil size={12} /> 编辑
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleDeleteCustom(pb)}
                          title="删除自定义流水线"
                          className="rounded-md p-1 text-slate-400 hover:bg-white hover:text-rose-600"
                        >
                          <Trash2 size={12} />
                        </button>
                      </>
                    ) : (
                      <button
                        type="button"
                        onClick={() => openEditEditor(pb, true)}
                        title="基于此模板复制并自定义子任务步骤"
                        className="inline-flex items-center gap-1 rounded-md px-1.5 py-1 text-[11px] text-slate-500 hover:bg-white hover:text-indigo-600"
                      >
                        <Copy size={12} /> 复制编排
                      </button>
                    )}
                  </div>
                </div>
                <div className="mt-2 flex flex-wrap items-center gap-1">
                  {pb.steps.map((step, idx) => {
                    const emp = step.employeeId
                      ? employees.find((e) => e.id === step.employeeId)
                      : undefined;
                    return (
                      <Fragment key={idx}>
                        {idx > 0 ? (
                          <ArrowRight size={10} className="shrink-0 text-slate-400" />
                        ) : null}
                        <span className="inline-flex items-center gap-1 rounded bg-white px-2 py-0.5 text-[10px] text-slate-600 ring-1 ring-inset ring-slate-200">
                          <span>{step.title}</span>
                          {emp ? (
                            <span className="font-mono text-violet-600">@{emp.handle}</span>
                          ) : null}
                        </span>
                      </Fragment>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </div>

        <Field label="所属项目" hint="所有阶段继承同一个项目">
          <select value={projectId} onChange={e => {
            const next = projects.find(p => p.id === e.target.value);
            if (!workDir || workDir === project?.workDir) setWorkDir(next?.workDir ?? "");
            setProjectId(e.target.value);
          }} className={inputClass}>
            <option value="">未归属</option>
            {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
        </Field>
        <Field label="流水线目标 / 主题">
          <input
            value={topic}
            onChange={(e) => setTopic(e.target.value)}
            placeholder="例如：修复 ERP 财务对账金额精度误差并补全单测"
            className={inputClass}
          />
        </Field>

        {extraInputVars.length > 0 ? (
          <div className="grid grid-cols-2 gap-3 rounded-xl border border-indigo-100 bg-indigo-50/40 p-3">
            {extraInputVars.map((v) => (
              <Field
                key={v.key}
                label={`${v.label || v.key}${v.required ? " *" : ""}`}
                hint={`占位符 {${v.key}}`}
              >
                <input
                  value={varValues[v.key] ?? ""}
                  onChange={(e) =>
                    setVarValues((prev) => ({ ...prev, [v.key]: e.target.value }))
                  }
                  placeholder={v.defaultValue || `填写 ${v.label || v.key}`}
                  className={inputClass}
                />
              </Field>
            ))}
          </div>
        ) : null}

        <div className="grid grid-cols-2 gap-3">
          <Field label="指定 CLI 工具（留空自动路由）">
            <select
              value={tool}
              onChange={(e) => setTool(e.target.value)}
              className={inputClass}
            >
              <option value="">自动路由可用 CLI</option>
              {cliTools.map((t) => (
                <option key={t.key} value={t.key}>
                  {t.name}
                </option>
              ))}
            </select>
          </Field>
          <Field label="自动验收命令（可选，用于代码实现阶段）">
            <input
              value={verifyCmd}
              onChange={(e) => setVerifyCmd(e.target.value)}
              placeholder="如 cargo test 或 npm test"
              className={inputClass}
            />
          </Field>
        </div>

        <Field label="本地工作目录（可选）">
          <input
            value={workDir}
            onChange={(e) => setWorkDir(e.target.value)}
            placeholder="/Users/..."
            className={inputClass}
          />
        </Field>

        <Toggle
          checked={autoRun}
          onChange={setAutoRun}
          label="所有阶段开启主动巡检自动执行（按依赖链依次接力）"
        />
      </div>
    </Modal>
  );
}

export function ClarificationModal({
  task,
  busy,
  onClose,
  onSubmit,
}: {
  task: TaskItem;
  busy: boolean;
  onClose: () => void;
  onSubmit: (answer: string, dispatchNow: boolean) => void;
}) {
  const [answer, setAnswer] = useState("");
  const [dispatchNow, setDispatchNow] = useState(true);

  return (
    <Modal
      open
      onClose={onClose}
      title="回复 AI 澄清问题"
      description={`任务「${task.title}」在执行过程中遇到需要你确认的决策`}
      width="max-w-lg"
      footer={
        <>
          <SecondaryButton onClick={onClose}>稍后处理</SecondaryButton>
          <PrimaryButton
            onClick={() => onSubmit(answer, dispatchNow)}
            disabled={busy || !answer.trim()}
          >
            {busy ? <Loader2 size={13} className="animate-spin" /> : null}
            提交回复并恢复
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-3">
        <div className="rounded-xl border border-amber-200 bg-amber-50/80 p-3 text-xs leading-5 text-amber-900">
          {task.clarificationQuestion}
        </div>
        <Field label="你的答复（将自动注入上下文供 AI 继续执行）">
          <textarea
            autoFocus
            value={answer}
            onChange={(e) => setAnswer(e.target.value)}
            rows={4}
            placeholder="写下你的选择或补充约束…"
            className={textareaClass}
          />
        </Field>
        <Toggle
          checked={dispatchNow}
          onChange={setDispatchNow}
          label="提交后立即重新派发任务"
        />
      </div>
    </Modal>
  );
}
