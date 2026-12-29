import { GoalDeliveriesButton } from "./goals/GoalDeliveriesButton";
import { canHoldStandup, standupHint } from "./goals/goalPolicy";
import NewGoalModal from "./goals/NewGoalModal";
import { useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import type {
  ClipboardEvent as ReactClipboardEvent,
  DragEvent as ReactDragEvent,
  KeyboardEvent as ReactKeyboardEvent,
  MouseEvent as ReactMouseEvent,
} from "react";
import { createPortal } from "react-dom";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  AtSign,
  BookPlus,
  Bookmark,
  Quote,
  Bot,
  Brain,
  ChevronUp,
  Copy,
  Forward,
  ExternalLink,
  FileText,
  FolderOpen,
  Image as ImageIcon,
  Info,
  Loader2,
  MessageSquare,
  Paperclip,
  Pause,
  Pencil,
  Pin,
  Play,
  Plus,
  Send,
  Sparkles,
  Target,
  Terminal,
  Trash2,
  Users,
  X,
} from "lucide-react";
import { writeText as writeClipboardText } from "@tauri-apps/plugin-clipboard-manager";
import { DraftWorkspace } from "../lib/drafts";
import { favoriteKey, isComposingMessage, matchMessage, quoteMessage, readFavorites, sameConversation } from "./chatTopicScope";
import { ChatTopicBar } from "./ChatTopicBar";
import { ChatForwardModal } from "./ChatForwardModal";
import { useSavedDraft } from "../lib/useSavedDraft";
import { projectsApi, type Project } from "../lib/projects";
import type { ChatTopic } from "../lib/types";
import { api } from "../lib/api";
import { employeeSummary, matchesEmployee } from "../lib/employeeDirectory";
import { useConfirm } from "../lib/confirm";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  Attachment,
  AttachmentInput,
  ChatGroup,
  ChatGroupInput,
  ChatMessage,
  DigitalEmployee,
  Goal,
  GoalInput,
  SopDistillDraft,
  ToastTone,
} from "../lib/types";
import { PlaybookModal } from "./tasks/AutonomyModals";
import {
  ATTACHMENT_MAX_BYTES,
  baseName,
  readFileAsDataUrl,
} from "./tasks/helpers";
import type { PendingAttachment } from "./tasks/helpers";
import { cn, errText } from "../lib/utils";
import { formatUnreadBadge, getGroupUnreadCount } from "../lib/chatUnread";
import type { ChatUnreadMap } from "../lib/chatUnread";
import { orderChatMessages } from "./chatOrder";
import {
  applyChunkToExecutionState,
  createInitialExecutionState,
} from "./chatProgress";
import type { ChatChunkEvent, ExecutionProgressState } from "./chatProgress";
import { ChatExecutionProgress } from "./ChatExecutionProgress";
import PrivateChatsView from "./PrivateChatsView";
import { MarkdownView } from "../components/Markdown";
import {
  EmptyState,
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  Toggle,
} from "../components/ui";

const AVATAR_BG: Record<string, string> = {
  indigo: "bg-indigo-600",
  emerald: "bg-emerald-600",
  amber: "bg-amber-500",
  rose: "bg-rose-600",
  sky: "bg-sky-600",
  violet: "bg-violet-600",
};

function empBg(color?: string): string {
  return (color && AVATAR_BG[color]) || "bg-indigo-600";
}

interface MentionOption {
  key: string;
  handle: string;
  name: string;
  role: string;
  color: string;
}



export default function ChatGroupsView({
  notify,
  onNavigateToTasks,
  activeGroupId: controlledActiveGroupId,
  onActiveGroupChange,
  unreadMap,
  onGroupsLoaded,
  initialPrivateSessionId,
  onConsumeInitialPrivateSessionId,
}: {
  notify: (message: string, tone?: ToastTone) => void;
  onNavigateToTasks?: (taskId?: string) => void;
  activeGroupId?: string | null;
  onActiveGroupChange?: (groupId: string | null) => void;
  unreadMap?: ChatUnreadMap;
  onGroupsLoaded?: (groupIds: string[]) => void;
  initialPrivateSessionId?: string | null;
  onConsumeInitialPrivateSessionId?: () => void;
}) {
  const confirm = useConfirm();
  const [chatMode, setChatMode] = useState<"groups" | "private">(
    initialPrivateSessionId ? "private" : "groups",
  );
  useEffect(() => {
    if (initialPrivateSessionId) {
      setChatMode("private");
    }
  }, [initialPrivateSessionId]);
  const [groups, setGroups] = useState<ChatGroup[]>([]);
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [internalActiveGroupId, setInternalActiveGroupId] = useState<string | null>(null);
  const activeGroupId =
    controlledActiveGroupId !== undefined ? controlledActiveGroupId : internalActiveGroupId;
  const activeGroupIdRef = useRef<string | null>(activeGroupId);
  activeGroupIdRef.current = activeGroupId;
  const setActiveGroupId = useCallback(
    (next: string | null | ((prev: string | null) => string | null)) => {
      if (onActiveGroupChange) {
        const resolved = typeof next === "function" ? next(activeGroupIdRef.current) : next;
        activeGroupIdRef.current = resolved;
        onActiveGroupChange(resolved);
      } else {
        setInternalActiveGroupId(next);
      }
    },
    [onActiveGroupChange],
  );
  const [rawMessages, setMessages] = useState<ChatMessage[]>([]);
  const [forwarding, setForwarding] = useState<ChatMessage | null>(null);
  const [topics, setTopics] = useState<ChatTopic[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [chosenTopic, setChosenTopic] = useState<ChatTopic | null>(null);
  const [unreadTopics, setUnreadTopics] = useState<Set<string>>(new Set());
  const [topicRefresh, setTopicRefresh] = useState(0);
  const refreshTopics = () => setTopicRefresh(n => n + 1);
  const activeTopic = chosenTopic?.groupId === activeGroupId ? chosenTopic : null;
  const activeTopicId = activeTopic?.id ?? null;
  const scope = JSON.stringify([activeGroupId, activeTopicId]);
  const session = useMemo(() => ({ scope }), [scope]);
  const scopeRef = useRef(session);
  scopeRef.current = session;
  const messageRequest = useRef(0);
  const messages = useMemo(() => rawMessages.filter(m => sameConversation(m, activeGroupId, activeTopicId)), [rawMessages, activeGroupId, activeTopicId]);

  useEffect(() => {
    if (!activeGroupId) return;
    let current = true;
    Promise.all([api.listChatTopics(activeGroupId), projectsApi.list()]).then(([items, choices]) => {
      if (!current) return;
      setTopics(items);
      setProjects(choices);
      setChosenTopic(prev => items.find(item => item.id === prev?.id) ?? null);
    }).catch(e => { if (current) notify(errText(e), "error"); });
    return () => { current = false; };
  }, [activeGroupId, topicRefresh, notify]);
  useTauriEvent("chat-topics-changed", refreshTopics);
  useTauriEvent("projects-changed", refreshTopics);
  const [msgLimit, setMsgLimit] = useState(50);
  const [loadingMoreMsgs, setLoadingMoreMsgs] = useState(false);
  const [liveProgress, setLiveProgress] = useState<Record<string, ExecutionProgressState>>({});
  const [queuedMessageIds, setQueuedMessageIds] = useState<Set<string>>(() => new Set());
  const [abortingIds, setAbortingIds] = useState<Set<string>>(() => new Set());
  const [draft, setDraft] = useState("");
  const [composerHeight, setComposerHeight] = useState<number>(() => {
    const saved = Number(window.localStorage.getItem("ws.chat.composerHeight"));
    return Number.isFinite(saved) && saved >= 72 && saved <= 420 ? saved : 88;
  });
  const startResizeComposer = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      e.preventDefault();
      const startY = e.clientY;
      const startH = composerHeight;
      let latestH = startH;
      const onMove = (ev: MouseEvent) => {
        latestH = Math.min(420, Math.max(72, startH + (startY - ev.clientY)));
        setComposerHeight(latestH);
      };
      const onUp = () => {
        window.localStorage.setItem("ws.chat.composerHeight", String(Math.round(latestH)));
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [composerHeight],
  );
  const [sending, setSending] = useState(false);
  const [showInspector, setShowInspector] = useState(() => window.innerWidth >= 1280);
  // 正在重新编辑的用户消息 ID（发送后替换原消息并重新触发相关员工）
  const [editingMessageId, setEditingMessageId] = useState<string | null>(null);
  // 用户消息右键菜单
  const [messageMenu, setMessageMenu] = useState<{
    message: ChatMessage;
    x: number;
    y: number;
  } | null>(null);

  // @ 联想菜单状态
  const [mentionQuery, setMentionQuery] = useState<string | null>(null);
  const [mentionIndex, setMentionIndex] = useState(0);

  // 群组编辑弹窗
  const [groupModalOpen, setGroupModalOpen] = useState(false);
  const [memberSearch, setMemberSearch] = useState("");
  const [editingGroup, setEditingGroup] = useState<ChatGroup | null>(null);
  const [groupForm, setGroupForm] = useState<{
    name: string;
    description: string;
    defaultWorkDir: string;
    memberIds: string[];
    pinned: boolean;
    contextMessageLimit: number;
  }>({
    name: "",
    description: "",
    defaultWorkDir: "",
    memberIds: [],
    pinned: false,
    contextMessageLimit: 15,
  });
  const [savingGroup, setSavingGroup] = useState(false);

  // 沉淀知识库弹窗
  const [knowledgeModal, setKnowledgeModal] = useState<{
    title: string;
    tagsText: string;
    messageIds: string[] | null;
  } | null>(null);
  const [savingKnowledge, setSavingKnowledge] = useState(false);
  const [distillDraft, setDistillDraft] = useState<SopDistillDraft | null>(null);
  const [distillingSop, setDistillingSop] = useState(false);

  // 日志查看弹窗
  const [logModal, setLogModal] = useState<{ title: string; content: string } | null>(null);
  // 待发送的群聊附件（支持粘贴截图 / 拖拽 / 选择文件）
  const [pendingAttachments, setPendingAttachments] = useState<PendingAttachment[]>([]);
  const [dragActive, setDragActive] = useState(false);
  // 附件预览弹窗
  const [previewModal, setPreviewModal] = useState<{
    name: string;
    kind: string;
    content: string;
  } | null>(null);
  // 长期目标（每日心跳 + A2A 自主协同）
  const [groupGoals, setGoals] = useState<Goal[]>([]);
  const goals = groupGoals.filter(g => g.groupId === activeGroupId && (g.projectId ?? null) === (activeTopic?.projectId ?? null));
  const [goalModalOpen, setGoalModalOpen] = useState(false);
  const [editingGoal, setEditingGoal] = useState<Goal | null>(null);
  const [savingGoal, setSavingGoal] = useState(false);
  const [runningGoalId, setRunningGoalId] = useState<string | null>(null);
  const [goalForm, setGoalForm] = useState<{
    title: string;
    description: string;
    successCriteria: string;
    ownerEmployeeId: string;
    status: "active" | "paused" | "completed" | "archived";
    scheduleKind: "daily" | "weekly" | "interval";
    scheduleValue: string;
    maxHops: number;
    dailyTurnBudget: number;
    totalTokenBudget?: number;
    currentState: string;
  }>({
    title: "",
    description: "",
    successCriteria: "",
    ownerEmployeeId: "",
    status: "active",
    scheduleKind: "daily",
    scheduleValue: "09:30",
    maxHops: 3,
    dailyTurnBudget: 8,
    currentState: "",
  });

  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const messagesScrollRef = useRef<HTMLDivElement | null>(null);
  const messagesEndRef = useRef<HTMLDivElement | null>(null);
  const isNearBottomRef = useRef(true);
  const prevScrollMetaRef = useRef<{ groupId: string | null; lastMsgId: string | null }>({
    groupId: null,
    lastMsgId: null,
  });
  // 进入重新编辑前暂存输入框里原本未发送的草稿与附件，取消编辑时原样恢复
  const savedDraftRef = useRef<{ draft: string; attachments: PendingAttachment[] } | null>(null);

  const employeeMap = useMemo(() => {
    const map = new Map<string, DigitalEmployee>();
    for (const emp of employees) map.set(emp.id, emp);
    return map;
  }, [employees]);

  const activeGroup = useMemo(
    () => groups.find((g) => g.id === activeGroupId) ?? null,
    [groups, activeGroupId],
  );

  const groupDraft = useSavedDraft({
    kind: "group", scope, enabled: !!activeGroup && !editingMessageId,
    title: [activeGroup?.name, activeTopic?.name].filter(Boolean).join(" / "),
    value: { draft, pendingAttachments },
    empty: !draft.trim() && !pendingAttachments.length,
    reset: () => { setDraft(""); setPendingAttachments([]); },
    restore: data => { setDraft(data.draft); setPendingAttachments(data.pendingAttachments); },
  });
  const workDir = activeTopic ? activeTopic.workDir : projects.length ? null : activeGroup?.defaultWorkDir;
  const activeMembers = useMemo(() => {
    if (!activeGroup) return [];
    const enabled = employees.filter((e) => e.enabled);
    if (activeGroup.memberIds.length === 0) return enabled;
    return activeGroup.memberIds
      .map((id) => employeeMap.get(id))
      .filter((e): e is DigitalEmployee => Boolean(e));
  }, [activeGroup, employees, employeeMap]);

  const mentionOptions = useMemo<MentionOption[]>(() => {
    if (mentionQuery === null) return [];
    const enabled = activeMembers.filter((e) => e.enabled);
    const q = mentionQuery.trim().toLowerCase();
    const matches = enabled.filter(e => matchesEmployee(e, q));
    // 输入完整标识时，优先于简介或技能包含该关键词的其他员工。
    if (q) matches.sort((a, b) => Number(b.handle.toLowerCase() === q) - Number(a.handle.toLowerCase() === q));
    const list: MentionOption[] = matches.map((e) => ({
      key: e.id,
      handle: e.handle,
      name: e.name,
      role: employeeSummary(e),
      color: e.avatarColor,
    }));
    if (enabled.length > 1 && ("全体成员".includes(q) || q === "all")) {
      list.push({
        key: "__all__",
        handle: "全体",
        name: "全体成员",
        role: `依次串行调用 ${enabled.length} 位员工`,
        color: "violet",
      });
    }
    return list;
  }, [mentionQuery, activeMembers]);

  const loadBase = useCallback(async () => {
    try {
      const [groupList, empList] = await Promise.all([
        api.listChatGroups(),
        api.listEmployees(false),
      ]);
      setGroups(groupList);
      setEmployees(empList);
      onGroupsLoaded?.(groupList.map((g) => g.id));
      setActiveGroupId((prev) => {
        if (prev && groupList.some((g) => g.id === prev)) return prev;
        return groupList[0]?.id ?? null;
      });
    } catch (error) {
      notify(`加载群聊数据失败：${errText(error)}`, "error");
    }
  }, [notify, onGroupsLoaded, setActiveGroupId]);

  const loadMessages = useCallback(
    async (groupId: string, limit: number) => {
      const seq = ++messageRequest.current;
      try {
        const list = await api.listChatMessages(groupId, limit, activeTopicId);
        if (seq !== messageRequest.current || scopeRef.current !== session) return;
        setMessages(list);
      } catch (error) {
        if (seq === messageRequest.current) notify(`加载群聊消息失败：${errText(error)}`, "error");
      } finally {
        if (seq === messageRequest.current) setLoadingMoreMsgs(false);
      }
    },
    [notify, session, activeTopicId],
  );

  useEffect(() => {
    void loadBase();
  }, [loadBase]);

  useEffect(() => {
    setMsgLimit(50);
    setForwarding(null);
    setMessages([]);
    setLiveProgress({});
    setPreviewModal(null);
    setLogModal(null);
    setKnowledgeModal(null);
    setMentionQuery(null);
    setSending(false);
    setUnreadTopics(prev => {
      const next = new Set(prev);
      next.delete(scope);
      return next;
    });
    setEditingMessageId(null);
    savedDraftRef.current = null;
    setMessageMenu(null);
    setQueuedMessageIds(new Set());
    setAbortingIds(new Set());
    isNearBottomRef.current = true;
  }, [scope]);

  useEffect(() => {
    if (!activeGroupId) {
      setMessages([]);
      return;
    }
    void loadMessages(activeGroupId, msgLimit);
  }, [activeGroupId, msgLimit, loadMessages]);

  // 仅在切换群组、或底部追加新消息且用户当前在底部附近（或用户刚发消息）时才自动滚底，
  // 避免点击「加载更早的历史消息」或向上翻看长回复时被强行拽回底部。
  useEffect(() => {
    const lastMsg = messages[messages.length - 1] ?? null;
    const lastMsgId = lastMsg?.id ?? null;
    const prev = prevScrollMetaRef.current;
    const groupChanged = prev.groupId !== activeGroupId;
    const appendedNew = lastMsgId !== null && lastMsgId !== prev.lastMsgId;
    prevScrollMetaRef.current = { groupId: activeGroupId, lastMsgId };

    if (groupChanged) {
      messagesEndRef.current?.scrollIntoView({ behavior: "auto" });
      return;
    }
    if (appendedNew && (isNearBottomRef.current || lastMsg?.senderType === "user")) {
      messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
    }
  }, [messages, activeGroupId]);

  const loadGoals = useCallback(async (groupId: string | null) => {
    if (!groupId) {
      setGoals([]);
      return;
    }
    try {
      const list = await api.listGoals(groupId);
      if (activeGroupIdRef.current === groupId) setGoals(list);
    } catch {
      // 忽略静默加载异常
    }
  }, []);

  useEffect(() => {
    void loadGoals(activeGroupId);
  }, [activeGroupId, loadGoals]);

  const openCreateGoalModal = () => {
    setEditingGoal(null);
    setGoalModalOpen(true);
  };

  const openEditGoalModal = (goal: Goal) => {
    setEditingGoal(goal);
    setGoalForm({
      title: goal.title,
      description: goal.description,
      successCriteria: goal.successCriteria,
      ownerEmployeeId: goal.ownerEmployeeId,
      status: (goal.status as "active" | "paused" | "completed" | "archived") || "active",
      scheduleKind: (goal.scheduleKind as "daily" | "weekly" | "interval") || "daily",
      scheduleValue: goal.scheduleValue || "09:30",
      maxHops: goal.maxHops || 3,
      dailyTurnBudget: goal.dailyTurnBudget,
      totalTokenBudget: goal.totalTokenBudget ?? undefined,
      currentState: goal.currentState || "",
    });
    setGoalModalOpen(true);
  };

  const handleSaveGoal = async () => {
    if (!activeGroup) return;
    if (!editingGoal) return;
    if (goalForm.totalTokenBudget != null && (!Number.isSafeInteger(goalForm.totalTokenBudget) || goalForm.totalTokenBudget <= 0)) {
      notify("总预算须为正整数", "error");
      return;
    }
    const title = goalForm.title.trim();
    if (!title) {
      notify("请填写长期目标标题", "error");
      return;
    }
    const ownerEmployeeId = goalForm.ownerEmployeeId;
    if (!ownerEmployeeId) {
      notify("请先为目标指定一位负责人（Owner）", "error");
      return;
    }
    setSavingGoal(true);
    try {
      const payload: GoalInput = {
        title,
        description: goalForm.description.trim(),
        successCriteria: goalForm.successCriteria.trim(),
        status: goalForm.status,
        groupId: activeGroup.id,
        ownerEmployeeId,
        workDir: editingGoal.workDir ?? null,
        scheduleKind: goalForm.scheduleKind,
        scheduleValue: goalForm.scheduleValue.trim() || "09:30",
        maxHops: Math.max(1, Math.min(8, Number(goalForm.maxHops) || 3)),
        totalTokenBudget: goalForm.totalTokenBudget,
        dailyTurnBudget: goalForm.totalTokenBudget == null ? Math.max(1, Math.min(50, Number(goalForm.dailyTurnBudget) || 8)) : undefined,
        currentState: goalForm.currentState.trim(),
      };
      await api.updateGoal(editingGoal.id, payload);
      notify("长期目标已更新", "success");
      setGoalModalOpen(false);
      await loadGoals(activeGroup.id);
    } catch (err) {
      notify(`保存长期目标失败：${errText(err)}`, "error");
    } finally {
      setSavingGoal(false);
    }
  };

  const handleToggleGoalStatus = async (goal: Goal) => {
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
      notify(nextStatus === "active" ? "已恢复目标每日站会" : "已暂停目标自动巡检", "success");
      await loadGoals(goal.groupId);
    } catch (err) {
      notify(`切换目标状态失败：${errText(err)}`, "error");
    }
  };

  const handleDeleteGoal = async (goal: Goal) => {
    const ok = await confirm({
      title: "删除长期目标",
      message: `确定要删除「${goal.title}」吗？历史群聊消息不会被删除。`,
      confirmLabel: "删除",
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteGoal(goal.id);
      notify("已删除长期目标", "success");
      await loadGoals(goal.groupId);
    } catch (err) {
      notify(`删除长期目标失败：${errText(err)}`, "error");
    }
  };

  const handleRunGoalNow = async (goal: Goal) => {
    setRunningGoalId(goal.id);
    try {
      await api.runGoalHeartbeatNow(goal.id);
      notify(`已发起「${goal.title}」站会，AI 团队正在自主协同处理`, "success");
      await loadGoals(goal.groupId);
    } catch (err) {
      notify(`发起站会失败：${errText(err)}`, "error");
    } finally {
      setRunningGoalId(null);
    }
  };

  useTauriEvent("chat-groups-changed", () => {
    void loadBase();
  });
  useTauriEvent("employees-changed", () => {
    void loadBase();
  });
  useTauriEvent("goals-changed", () => {
    refreshTopics();
    if (activeGroupId) void loadGoals(activeGroupId);
  });
  useTauriEvent<ChatMessage>("chat-message-created", (msg) => {
    if (msg.topicId && !topics.some(t => t.id === msg.topicId)) refreshTopics();
    if (!sameConversation(msg, activeGroupId, activeTopicId)) {
      if (msg.status === "done") setUnreadTopics(prev => new Set(prev).add(JSON.stringify([msg.groupId, msg.topicId ?? null])));
      return;
    }
    setMessages((prev) =>
      prev.some((item) => item.id === msg.id) ? prev : [...prev, msg],
    );
    if (msg.status === "running" || msg.status === "streaming") {
      setLiveProgress((prev) =>
        msg.id in prev ? prev : { ...prev, [msg.id]: createInitialExecutionState() },
      );
    }
  });
  useTauriEvent<ChatMessage>("chat-message-updated", (msg) => {
    if (!sameConversation(msg, activeGroupId, activeTopicId)) {
      if (msg.status === "done" || msg.status === "failed") setUnreadTopics(prev => new Set(prev).add(JSON.stringify([msg.groupId, msg.topicId ?? null])));
      return;
    }
    setMessages((prev) => prev.map((item) => (item.id === msg.id ? msg : item)));
    if (msg.status !== "running" && msg.status !== "streaming") {
      setLiveProgress((prev) => {
        if (!(msg.id in prev)) return prev;
        const next = { ...prev };
        delete next[msg.id];
        return next;
      });
    }
  });
  useTauriEvent<ChatChunkEvent>("chat-message-chunk", (chunk) => {
    if (chunk.groupId !== activeGroupId || !messages.some(m => m.id === chunk.messageId)) return;
    setLiveProgress((prev) => ({
      ...prev,
      [chunk.messageId]: applyChunkToExecutionState(prev[chunk.messageId], chunk),
    }));
  });
  useTauriEvent<{ groupId: string; topicId?: string }>("chat-messages-cleared", (payload) => {
    if (payload.groupId === activeGroupId && (payload.topicId ?? null) === activeTopicId) {
      messageRequest.current++;
      setMessages([]);
      setLiveProgress({});
      setQueuedMessageIds(new Set());
      setAbortingIds(new Set());
    }
  });
  useTauriEvent<{ groupId: string; messageId: string; queued: boolean }>(
    "chat-message-queued",
    (payload) => {
      if (payload.groupId !== activeGroupId) return;
      setQueuedMessageIds((prev) => {
        const next = new Set(prev);
        if (payload.queued) next.add(payload.messageId);
        else next.delete(payload.messageId);
        return next;
      });
    },
  );
  useTauriEvent<{ groupId: string; messageId: string }>(
    "chat-message-deleted",
    (payload) => {
      if (payload.groupId !== activeGroupId) return;
      setMessages((prev) => prev.filter((item) => item.id !== payload.messageId));
      setEditingMessageId((prev) => (prev === payload.messageId ? null : prev));
      setQueuedMessageIds((prev) => {
        if (!prev.has(payload.messageId)) return prev;
        const next = new Set(prev);
        next.delete(payload.messageId);
        return next;
      });
      setLiveProgress((prev) => {
        if (!(payload.messageId in prev)) return prev;
        const next = { ...prev };
        delete next[payload.messageId];
        return next;
      });
    },
  );

  // 右键菜单：点击空白处 / 滚动 / Esc 关闭
  useEffect(() => {
    if (!messageMenu) return;
    const close = () => setMessageMenu(null);
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    window.addEventListener("click", close);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [messageMenu]);

  const openCreateGroup = () => {
    setEditingGroup(null);
    setGroupForm({
      name: "",
      description: "",
      defaultWorkDir: "",
      memberIds: employees.filter((e) => e.enabled).map((e) => e.id),
      pinned: false,
      contextMessageLimit: 15,
    });
    setMemberSearch("");
    setGroupModalOpen(true);
  };

  const openEditGroup = (group: ChatGroup) => {
    setEditingGroup(group);
    setGroupForm({
      name: group.name,
      description: group.description,
      defaultWorkDir: group.defaultWorkDir ?? "",
      memberIds: [...group.memberIds],
      pinned: group.pinned,
      contextMessageLimit: group.contextMessageLimit || 15,
    });
    setMemberSearch("");
    setGroupModalOpen(true);
  };

  const openSaveKnowledgeModal = (msg?: ChatMessage) => {
    if (!activeGroup) return;
    const today = new Date().toISOString().slice(0, 10);
    if (msg) {
      const emp = employeeMap.get(msg.senderId);
      const ids = msg.replyToId ? [msg.replyToId, msg.id] : [msg.id];
      setKnowledgeModal({
        title: `${emp?.name ?? "数字员工"}对话沉淀-${today}`,
        tagsText: `群聊沉淀, ${activeGroup.name}`,
        messageIds: ids,
      });
    } else {
      setKnowledgeModal({
        title: `群聊沉淀-${activeGroup.name}-${today}`,
        tagsText: `群聊沉淀, ${activeGroup.name}`,
        messageIds: null,
      });
    }
  };

  const handleConfirmSaveKnowledge = async () => {
    if (!activeGroup || !knowledgeModal || savingKnowledge) return;
    const title = knowledgeModal.title.trim();
    if (!title) {
      notify("请填写知识库文档标题", "error");
      return;
    }
    setSavingKnowledge(true);
    try {
      const tags = knowledgeModal.tagsText
        .split(/[,，]+/)
        .map((t) => t.trim())
        .filter(Boolean);
      const doc = await api.saveChatToKnowledge(
        activeGroup.id,
        title,
        knowledgeModal.messageIds,
        tags,
        activeTopicId,
      );
      notify(`已沉淀至知识库：${doc.title}`, "success");
      setKnowledgeModal(null);
    } catch (error) {
      notify(`沉淀知识库失败：${errText(error)}`, "error");
    } finally {
      setSavingKnowledge(false);
    }
  };

  const handleDistillGroupSop = async () => {
    if (!activeGroup || distillingSop) return;
    setDistillingSop(true);
    try {
      const draft = await api.distillSopDraft({
        source: {
          kind: "chat_group",
          group_id: activeGroup.id,
          limit_messages: Math.max(activeGroup.contextMessageLimit || 15, 25),
        },
        hintName: `${activeGroup.name} SOP`,
        includeAntiPatterns: true,
        includeVerifyCmd: true,
      });
      setDistillDraft(draft);
    } catch (error) {
      notify(`提炼群聊 SOP 失败：${errText(error)}`, "error");
    } finally {
      setDistillingSop(false);
    }
  };

  const handleSaveToProjectMemory = async (msg: ChatMessage) => {
    if (!activeGroup) return;
    const emp = employeeMap.get(msg.senderId);
    const excerpt = msg.content.trim().slice(0, 600);
    if (!excerpt) {
      notify("该条消息正文为空，无法写入记忆卡", "info");
      return;
    }
    const entry = `[群聊/${activeGroup.name}${emp ? ` · ${emp.name}` : ""}] ${excerpt}`;
    try {
      await api.saveChatToProjectMemory(activeGroup.id, entry, "群聊沉淀经验");
      notify("已写入当前群绑定目录的 MEMORY.md 项目记忆卡", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const pickGroupWorkDir = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择群组默认本地项目目录",
      });
      if (typeof picked === "string" && picked.trim()) {
        setGroupForm((prev) => ({ ...prev, defaultWorkDir: picked }));
      }
    } catch (error) {
      notify(`选择目录失败：${errText(error)}`, "error");
    }
  };

  const handleSaveGroup = async () => {
    if (!groupForm.name.trim()) {
      notify("请填写群组名称", "error");
      return;
    }
    setSavingGroup(true);
    try {
      const payload: ChatGroupInput = {
        name: groupForm.name.trim(),
        description: groupForm.description.trim(),
        defaultWorkDir: groupForm.defaultWorkDir.trim() || null,
        memberIds: groupForm.memberIds,
        pinned: groupForm.pinned,
        contextMessageLimit: groupForm.contextMessageLimit,
      };
      if (editingGroup) {
        await api.updateChatGroup(editingGroup.id, payload);
        notify("群组设置已保存", "success");
      } else {
        const created = await api.createChatGroup(payload);
        setActiveGroupId(created.id);
        notify(`已创建群组「${created.name}」`, "success");
      }
      setGroupModalOpen(false);
      void loadBase();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingGroup(false);
    }
  };

  const handleDeleteGroup = async (group: ChatGroup) => {
    const ok = await confirm({
      title: "删除聊天群组",
      message: `确定删除群组「${group.name}」及其全部聊天记录吗？此操作不可恢复。`,
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteChatGroup(group.id);
      notify(`已删除群组「${group.name}」`, "success");
      void loadBase();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleClearMessages = async () => {
    if (!activeGroup) return;
    const ok = await confirm({
      title: "清空聊天记录",
      message: `确定清空「${activeGroup.name} / ${activeTopic?.name ?? "公共讨论"}」的全部消息吗？`,
      danger: true,
    });
    if (!ok) return;
    try {
      await api.clearChatMessages(activeGroup.id, activeTopicId);
      notify("已清空群聊记录", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const insertAtHandle = (handle: string) => {
    const el = inputRef.current;
    const tag = `@${handle} `;
    if (!el) {
      setDraft((prev) => `${prev}${prev && !prev.endsWith(" ") ? " " : ""}${tag}`);
      return;
    }
    const start = el.selectionStart ?? draft.length;
    const end = el.selectionEnd ?? draft.length;
    const before = draft.slice(0, start);
    const after = draft.slice(end);
    // 若当前正在输入 @xxx 补全，替换掉最后一个未闭合的 @token
    const replacedBefore = before.replace(/@[^\s@]*$/, "");
    const prefix = mentionQuery !== null ? replacedBefore : before;
    const nextText = `${prefix}${tag}${after}`;
    setDraft(nextText);
    setMentionQuery(null);
    setMentionIndex(0);
    window.requestAnimationFrame(() => {
      el.focus();
      const caret = prefix.length + tag.length;
      el.setSelectionRange(caret, caret);
    });
  };

  const insertLocalDirIntoDraft = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择要插入消息的本地目录",
      });
      if (scopeRef.current !== session) return;
      if (typeof picked === "string" && picked.trim()) {
        setDraft((prev) => `${prev}${prev && !prev.endsWith(" ") ? " " : ""}${picked} `);
        inputRef.current?.focus();
      }
    } catch (error) {
      notify(`选择目录失败：${errText(error)}`, "error");
    }
  };

  const handleDraftChange = (value: string, selectionStart: number) => {
    setDraft(value);
    const beforeCaret = value.slice(0, selectionStart);
    const match = beforeCaret.match(/(?:^|\s)@([^\s@]*)$/);
    if (match) {
      setMentionQuery(match[1]);
      setMentionIndex(0);
    } else {
      setMentionQuery(null);
    }
  };

  const addBrowserFiles = async (files: File[]) => {
    if (files.length === 0) return;
    if (editingMessageId) {
      notify("重新编辑消息时暂不支持新增附件，请先取消编辑", "info");
      return;
    }
    const accepted = files.filter((file) => {
      if (file.size > ATTACHMENT_MAX_BYTES) {
        notify(`「${file.name}」超过 50MB，未添加`, "error");
        return false;
      }
      return true;
    });
    if (accepted.length === 0) return;
    try {
      const items = await Promise.all(
        accepted.map(async (file, index) => {
          const dataUrl = await readFileAsDataUrl(file);
          const isImage = file.type.startsWith("image/");
          return {
            key: `${Date.now()}-${index}-${file.name}`,
            name: file.name || `粘贴的图片-${index + 1}.png`,
            size: file.size,
            dataBase64: dataUrl,
            preview: isImage ? dataUrl : undefined,
          } satisfies PendingAttachment;
        }),
      );
      if (scopeRef.current === session) setPendingAttachments((prev) => [...prev, ...items]);
    } catch (error) {
      notify(`读取附件失败：${errText(error)}`, "error");
    }
  };

  const handleDraftPaste = (event: ReactClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(event.clipboardData?.files ?? []);
    if (files.length === 0) return;
    event.preventDefault();
    void addBrowserFiles(files);
  };

  const handleComposerDrop = (event: ReactDragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragActive(false);
    const files = Array.from(event.dataTransfer?.files ?? []);
    if (files.length > 0) void addBrowserFiles(files);
  };

  const pickChatAttachments = async () => {
    if (editingMessageId) {
      notify("重新编辑消息时暂不支持新增附件，请先取消编辑", "info");
      return;
    }
    try {
      const picked = await openDialog({
        multiple: true,
        title: "选择要发送的图片或文档附件",
        filters: [
          {
            name: "图片与文档",
            extensions: [
              "png",
              "jpg",
              "jpeg",
              "gif",
              "webp",
              "bmp",
              "svg",
              "pdf",
              "docx",
              "xlsx",
              "csv",
              "txt",
              "md",
              "json",
              "yaml",
              "yml",
              "log",
              "zip",
            ],
          },
        ],
      });
      if (!picked) return;
      const list = Array.isArray(picked) ? picked : [picked];
      if (scopeRef.current !== session) return;
      setPendingAttachments((prev) => {
        const added: PendingAttachment[] = [];
        for (const path of list) {
          if (prev.some((item) => item.path === path)) continue;
          added.push({ key: `path-${path}`, name: baseName(path), size: 0, path });
        }
        return [...prev, ...added];
      });
    } catch (error) {
      notify(`选择附件失败：${errText(error)}`, "error");
    }
  };

  const openChatAttachment = async (messageId: string, att: Attachment) => {
    try {
      const content = await api.readChatAttachment(messageId, att.id);
      if (scopeRef.current === session) setPreviewModal({ name: att.name, kind: att.kind, content });
    } catch (error) {
      notify(errText(error), "info");
    }
  };

  const handleSend = async () => {
    if (!activeGroup || sending || activeTopic?.archived || session !== scopeRef.current) return;
    const text = draft.trim();
    if (!text && pendingAttachments.length === 0) return;
    if (editingMessageId && !text) return;
    setSending(true);
    setMentionQuery(null);
    try {
      if (editingMessageId) {
        // 重新编辑：替换原消息内容，后端会中止并移除旧回复、按新内容重新触发相关员工
        const updated = await api.editChatMessage(activeGroup.id, editingMessageId, text);
        if (scopeRef.current !== session) return;
        setMessages((prev) =>
          prev.map((item) => (item.id === updated.id ? updated : item)),
        );
        setDraft("");
        setPendingAttachments([]);
        setEditingMessageId(null);
        savedDraftRef.current = null;
        notify(
          updated.mentions.length > 0
            ? "消息已更新，相关数字员工已重新开始执行"
            : "消息已更新（未 @ 数字员工，未触发执行）",
          updated.mentions.length > 0 ? "success" : "info",
        );
        return;
      }
      const files: AttachmentInput[] = pendingAttachments.map((item) =>
        item.path
          ? { name: item.name, path: item.path }
          : { name: item.name, dataBase64: item.dataBase64 },
      );
      const finish = groupDraft.submission();
      const res = await api.sendChatMessage(activeGroup.id, text, files, activeTopicId);
      if (!finish() || scopeRef.current !== session) return;
      setDraft("");
      setPendingAttachments([]);
      setMessages((prev) =>
        prev.some((m) => m.id === res.userMessage.id) ? prev : [...prev, res.userMessage],
      );
      if (res.triggeredEmployeeIds.length === 0) {
        notify("消息已发送（提示：输入 @员工名 可唤醒数字员工执行任务）", "info");
      }
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      if (scopeRef.current === session) setSending(false);
    }
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    if (isComposingMessage(event)) return;
    if (mentionQuery !== null && mentionOptions.length > 0) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setMentionIndex((i) => (i + 1) % mentionOptions.length);
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        setMentionIndex((i) => (i - 1 + mentionOptions.length) % mentionOptions.length);
        return;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        event.preventDefault();
        const chosen = mentionOptions[mentionIndex] ?? mentionOptions[0];
        if (chosen) insertAtHandle(chosen.handle);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setMentionQuery(null);
        return;
      }
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      void handleSend();
    }
  };

  const handleAbort = async (messageId: string) => {
    if (abortingIds.has(messageId)) return;
    setAbortingIds((prev) => new Set(prev).add(messageId));
    try {
      await api.abortChatMessage(messageId);
      notify("已中止该数字员工回复", "info");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setAbortingIds((prev) => {
        if (!prev.has(messageId)) return prev;
        const next = new Set(prev);
        next.delete(messageId);
        return next;
      });
    }
  };

  const handleCancelQueued = async (messageId: string) => {
    if (!activeGroup) return;
    try {
      await api.cancelQueuedChatMessage(activeGroup.id, messageId);
      setQueuedMessageIds((prev) => {
        const next = new Set(prev);
        next.delete(messageId);
        return next;
      });
      notify("已取消该消息的排队执行", "info");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const openMessageMenu = (event: ReactMouseEvent, msg: ChatMessage) => {
    event.preventDefault();
    const menuWidth = 160;
    const menuHeight = 128;
    const padding = 8;
    setMessageMenu({
      message: msg,
      x: Math.max(padding, Math.min(event.clientX, window.innerWidth - menuWidth - padding)),
      y: Math.max(padding, Math.min(event.clientY, window.innerHeight - menuHeight - padding)),
    });
  };

  const handleCopyMessage = async (msg: ChatMessage) => {
    setMessageMenu(null);
    try {
      await writeClipboardText(msg.content);
      notify("消息内容已复制到剪贴板", "success");
    } catch (error) {
      notify(`复制失败：${errText(error)}`, "error");
    }
  };

  const handleStartEditMessage = (msg: ChatMessage) => {
    setMessageMenu(null);
    if (!editingMessageId) {
      savedDraftRef.current = { draft, attachments: pendingAttachments };
    }
    setEditingMessageId(msg.id);
    setDraft(msg.content);
    setMentionQuery(null);
    setPendingAttachments([]);
    requestAnimationFrame(() => {
      const input = inputRef.current;
      if (!input) return;
      input.focus();
      const end = input.value.length;
      input.setSelectionRange(end, end);
    });
  };

  const cancelEditingMessage = () => {
    setEditingMessageId(null);
    setMentionQuery(null);
    if (savedDraftRef.current) {
      setDraft(savedDraftRef.current.draft);
      setPendingAttachments(savedDraftRef.current.attachments);
      savedDraftRef.current = null;
    } else {
      setDraft("");
    }
  };

  const handleDeleteMessage = async (msg: ChatMessage) => {
    setMessageMenu(null);
    const ok = await confirm({
      title: "删除消息",
      message:
        "确定删除这条消息及其对应的员工回复吗？若数字员工仍在执行，将同时中止执行。此操作不可恢复。",
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteChatMessage(msg.id);
      if (scopeRef.current !== session) return;
      setMessages((prev) =>
        prev.filter((item) => item.id !== msg.id && item.replyToId !== msg.id),
      );
      if (editingMessageId === msg.id) {
        setEditingMessageId(null);
        setDraft("");
      }
      notify("消息已删除", "info");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const openMessageLog = async (msg: ChatMessage) => {
    if (!activeGroup) return;
    try {
      const log = await api.getChatMessageLog(activeGroup.id, msg.id);
      if (scopeRef.current !== session) return;
      const emp = employeeMap.get(msg.senderId);
      setLogModal({
        title: `运行日志 · ${emp?.name ?? "数字员工"}`,
        content: log || "（暂无运行日志）",
      });
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const orderedMessages = useMemo(() => orderChatMessages(messages), [messages]);

  const workspace = useContext(DraftWorkspace);
  const favoritesKey = favoriteKey(workspace, activeGroupId, activeTopicId);
  const [savedFavorites, setSavedFavorites] = useState<{ key: string; ids: Set<string> }>();
  const favorites = useMemo(() => savedFavorites?.key === favoritesKey
    ? savedFavorites.ids : readFavorites(favoritesKey), [favoritesKey, savedFavorites]);
  const [searchText, setSearchText] = useState("");
  const [onlyFavorites, setOnlyFavorites] = useState(false);
  const [located, setLocated] = useState("");
  useEffect(() => {
    setSearchText("");
    setOnlyFavorites(false);
    setLocated("");
  }, [favoritesKey]);
  const speaker = (m: ChatMessage) => m.senderType === "user" ? "我"
    : m.senderType === "system" ? "系统" : employeeMap.get(m.senderId)?.name ?? "数字员工";
  const matches = onlyFavorites || searchText.trim()
    ? orderedMessages.filter(m => (!onlyFavorites || favorites.has(m.id)) && matchMessage(m, speaker(m), searchText))
    : [];
  const matchIndex = matches.findIndex(m => m.id === located);
  const locate = (direction: number) => {
    if (!matches.length) return;
    const index = matchIndex < 0 ? (direction === 1 ? 0 : matches.length - 1)
      : (matchIndex + direction + matches.length) % matches.length;
    const id = matches[index].id;
    setLocated(id);
    const el = document.getElementById("ws-chat-msg-" + id);
    el?.scrollIntoView({ block: "center" });
  };
  const toggleFavorite = (id: string) => {
    const next = readFavorites(favoritesKey);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    try {
      localStorage.setItem(favoritesKey, JSON.stringify([...next]));
      setSavedFavorites({ key: favoritesKey, ids: next });
      setLocated("");
    } catch { notify("本机收藏写入失败，请检查可用空间", "error"); }
  };
  const messageActions = (m: ChatMessage) => (
    <span className="inline-flex items-center gap-1 text-[11px]">
      <button type="button" className={cn("inline-flex items-center gap-1 rounded px-1.5 py-1 hover:bg-slate-100",
        favorites.has(m.id) ? "text-amber-700" : "text-slate-500")}
        aria-pressed={favorites.has(m.id)} onClick={() => toggleFavorite(m.id)}>
        <Bookmark size={12} fill={favorites.has(m.id) ? "currentColor" : "none"} />
        {favorites.has(m.id) ? "已收藏" : "收藏"}
      </button>
      {!activeTopic?.archived && !editingMessageId && m.content.trim() && (
        <button type="button" onClick={() => {
          setDraft(prev => quoteMessage(speaker(m), m.content) + prev);
          setMentionQuery(null);
          inputRef.current?.focus();
        }} title="引用前 200 字，不唤醒原消息中的员工"
          className="inline-flex items-center gap-1 rounded px-1.5 py-1 text-slate-500 hover:bg-slate-100">
          <Quote size={12} />引用
        </button>
      )}
      {activeTopic && !activeTopic.archived && m.status === "done" && m.content.trim() && (
        <button type="button" onClick={() => setForwarding(m)}
          className="inline-flex items-center gap-1 rounded px-1.5 py-1 text-slate-500 hover:bg-slate-100">
          <Forward size={12} />转发
        </button>
      )}
    </span>
  );

  const recentLinkedTasks = useMemo(() => {
    const ids: string[] = [];
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      for (const tid of messages[i].linkedTaskIds) {
        if (!ids.includes(tid)) ids.push(tid);
      }
    }
    return ids.slice(0, 8);
  }, [messages]);

  const modeSwitcher = (
    <div className="border-b border-slate-100 p-2">
      <div className="grid grid-cols-2 gap-1 rounded-xl bg-slate-100 p-0.5 text-[11px] font-medium">
        <button
          type="button"
          onClick={() => setChatMode("groups")}
          className={cn(
            "inline-flex items-center justify-center gap-1 rounded-lg py-1.5 transition",
            chatMode === "groups"
              ? "bg-white text-indigo-700 shadow-sm"
              : "text-slate-600 hover:text-slate-900",
          )}
        >
          <Users size={12} /> 多员工群聊
        </button>
        <button
          type="button"
          onClick={() => setChatMode("private")}
          className={cn(
            "inline-flex items-center justify-center gap-1 rounded-lg py-1.5 transition",
            chatMode === "private"
              ? "bg-white text-indigo-700 shadow-sm"
              : "text-slate-600 hover:text-slate-900",
          )}
        >
          <MessageSquare size={12} /> AI 私聊记录
        </button>
      </div>
    </div>
  );

  if (chatMode === "private") {
    return (
      <PrivateChatsView
        notify={notify}
        onNavigateToTasks={onNavigateToTasks}
        initialSessionId={initialPrivateSessionId}
        onConsumeInitialSessionId={onConsumeInitialPrivateSessionId}
        modeSwitcher={modeSwitcher}
      />
    );
  }

  return (
    <div className="flex h-full overflow-hidden bg-slate-50">
      {/* 左侧群组列表 */}
      <aside className="flex w-64 shrink-0 flex-col border-r border-slate-200 bg-white">
        {modeSwitcher}
        <div className="flex items-center justify-between border-b border-slate-100 px-4 py-3.5">
          <div>
            <h1 className="text-sm font-semibold text-slate-900">聊天群组</h1>
            <p className="text-[11px] text-slate-400">@ 数字员工协同工作</p>
          </div>
          <button
            type="button"
            onClick={openCreateGroup}
            title="新建群组"
            className="rounded-lg bg-indigo-600 p-1.5 text-white shadow-sm transition hover:bg-indigo-500"
          >
            <Plus size={15} />
          </button>
        </div>

        <div className="flex-1 space-y-1 overflow-y-auto p-2.5">
          {groups.length === 0 ? (
            <p className="px-3 py-8 text-center text-xs text-slate-400">
              点击右上角「+」创建群组
            </p>
          ) : (
            groups.map((group) => {
              const active = group.id === activeGroupId;
              const unreadCount = unreadMap ? getGroupUnreadCount(unreadMap, group.id) : 0;
              return (
                <div
                  key={group.id}
                  onClick={() => setActiveGroupId(group.id)}
                  className={cn(
                    "group cursor-pointer rounded-xl border px-3 py-2.5 transition",
                    active
                      ? "border-indigo-200 bg-indigo-50/70"
                      : "border-transparent hover:bg-slate-50",
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-1.5">
                      {group.pinned ? (
                        <Pin size={11} className="shrink-0 text-indigo-500" />
                      ) : null}
                      <span
                        className={cn(
                          "truncate text-xs font-semibold",
                          active ? "text-indigo-900" : "text-slate-800",
                        )}
                      >
                        {group.name}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-1">
                      <div className="hidden items-center gap-0.5 group-hover:flex">
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            openEditGroup(group);
                          }}
                          className="rounded p-1 text-slate-400 hover:bg-white hover:text-indigo-600"
                          title="编辑群组"
                        >
                          <Pencil size={11} />
                        </button>
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            void handleDeleteGroup(group);
                          }}
                          className="rounded p-1 text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                          title="删除群组"
                        >
                          <Trash2 size={11} />
                        </button>
                      </div>
                      {unreadCount > 0 ? (
                        <span
                          className="inline-flex h-[18px] min-w-[18px] shrink-0 items-center justify-center rounded-full bg-[#FA5151] px-1.5 text-[10px] font-semibold leading-none text-white shadow-sm"
                          title={`${unreadCount} 条数字员工新回复`}
                          aria-label={`${unreadCount} 条未读消息`}
                        >
                          {formatUnreadBadge(unreadCount)}
                        </span>
                      ) : null}
                    </div>
                  </div>
                  <div className="mt-1 flex items-center justify-between text-[11px] text-slate-400">
                    <span className="inline-flex items-center gap-1">
                      <Users size={11} />
                      {group.memberIds.length || employees.filter((e) => e.enabled).length} 位员工
                    </span>
                    <span className="max-w-[110px] truncate" title={group.defaultWorkDir ?? ""}>
                      {group.defaultWorkDir
                        ? group.defaultWorkDir.split(/[\\/]/).filter(Boolean).pop()
                        : "未绑目录"}
                    </span>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </aside>

      {/* 中间主聊天区 */}
      <section className="flex min-w-0 flex-1 flex-col">
        {!activeGroup ? (
          <div className="flex flex-1 items-center justify-center p-8">
            <EmptyState
              icon={<MessageSquare size={22} />}
              title="选择或新建一个聊天群组"
              description="在群组里通过 @Jase、@晓诗 等数字员工协作完成建单、开发、导入资料与代码审查。"
              action={
                <PrimaryButton onClick={openCreateGroup}>
                  <Plus size={14} /> 新建聊天群组
                </PrimaryButton>
              }
            />
          </div>
        ) : (
          <>
            <header className="flex items-center justify-between gap-3 border-b border-slate-200 bg-white px-5 py-3">
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <h2 className="truncate text-sm font-semibold text-slate-900">
                    {activeGroup.name}
                  </h2>
                  {workDir ? (
                    <span
                      className="hidden max-w-xs truncate rounded-md bg-slate-100 px-2 py-0.5 font-mono text-[11px] text-slate-500 sm:inline-block"
                      title={workDir}
                    >
                      {workDir}
                    </span>
                  ) : null}
                </div>
                {activeGroup.description ? (
                  <p className="mt-0.5 truncate text-[11px] text-slate-500">
                    {activeGroup.description}
                  </p>
                ) : null}
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <SecondaryButton
                  onClick={() => void handleDistillGroupSop()}
                  disabled={messages.length === 0 || activeTopic?.archived || distillingSop}
                  className="px-2.5 py-1.5"
                  title="基于当前群最近协作记录，反向提炼为可复用的 SOP 流水线"
                >
                  {distillingSop ? <Loader2 size={12} className="animate-spin" /> : <Sparkles size={12} />} 提炼 SOP
                </SecondaryButton>
                <SecondaryButton
                  onClick={() => openSaveKnowledgeModal()}
                  disabled={messages.length === 0 || activeTopic?.archived}
                  className="px-2.5 py-1.5"
                  title="将当前群最近对话一键整理沉淀到知识库"
                >
                  <BookPlus size={12} /> 沉淀知识库
                </SecondaryButton>
                <SecondaryButton onClick={() => openEditGroup(activeGroup)} className="px-2.5 py-1.5">
                  <Pencil size={12} /> 群设置
                </SecondaryButton>
                <SecondaryButton onClick={() => void handleClearMessages()} disabled={activeTopic?.archived} className="px-2.5 py-1.5">
                  <Trash2 size={12} /> 清空
                </SecondaryButton>
                <button
                  type="button"
                  onClick={() => setShowInspector((v) => !v)}
                  title="切换右侧群信息面板"
                  className={cn(
                    "rounded-lg border p-1.5 transition",
                    showInspector
                      ? "border-indigo-200 bg-indigo-50 text-indigo-600"
                      : "border-slate-200 bg-white text-slate-500 hover:bg-slate-50",
                  )}
                >
                  <Info size={14} />
                </button>
              </div>
            </header>

            <ChatTopicBar key={activeGroup.id} groupId={activeGroup.id}
              topics={topics.filter(t => t.groupId === activeGroup.id)} projects={projects} topic={activeTopic}
              notify={notify} onChoose={setChosenTopic} onRefresh={refreshTopics}
              unread={new Set(["", ...topics.map(t => t.id)].filter(id => unreadTopics.has(JSON.stringify([activeGroup.id, id || null]))))} />

            <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-slate-200 bg-white/80 px-5 py-1.5 text-xs">
              <input type="search" value={searchText} aria-label="搜索已加载消息"
                className="min-w-32 flex-1 rounded-lg border border-slate-200 bg-white px-2 py-1.5"
                placeholder="搜索正文、发送者、附件名或任务 ID"
                onChange={event => { setSearchText(event.target.value); setLocated(""); }}
                onKeyDown={event => {
                  if (!isComposingMessage(event) && event.key === "Enter") locate(event.shiftKey ? -1 : 1);
                }} />
              <button type="button" aria-pressed={onlyFavorites}
                className={cn("rounded-lg px-2 py-1.5", onlyFavorites ? "bg-amber-100 text-amber-900" : "text-slate-600 hover:bg-slate-100")}
                onClick={() => { setOnlyFavorites(prev => !prev); setLocated(""); }}>
                只看收藏
              </button>
              <span className="text-slate-500">本话题已加载 {messages.length} 条{msgLimit === 500 ? "（上限 500）" : ""}</span>
              {onlyFavorites || searchText.trim() ? <>
                <span aria-live="polite">{matches.length ? (matchIndex < 0 ? matches.length + " 条匹配" : (matchIndex + 1) + " / " + matches.length) : "无匹配"}</span>
                <button type="button" disabled={!matches.length} className="text-indigo-600 disabled:text-slate-400" onClick={() => locate(-1)}>上一条</button>
                <button type="button" disabled={!matches.length} className="text-indigo-600 disabled:text-slate-400" onClick={() => locate(1)}>下一条</button>
                {messages.length >= msgLimit && msgLimit < 500 &&
                  <button type="button" className="text-indigo-600" disabled={loadingMoreMsgs}
                    onClick={() => {setLoadingMoreMsgs(true);setMsgLimit(n => Math.min(500,n + 50));}}>加载更早</button>}
              </> : null}
            </div>
            {/* 消息列表 */}
            <div
              ref={messagesScrollRef}
              onScroll={() => {
                const el = messagesScrollRef.current;
                if (!el) return;
                isNearBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 120;
              }}
              className="flex-1 space-y-4 overflow-y-auto px-5 py-5"
            >
              {messages.length >= msgLimit && msgLimit < 500 ? (
                <div className="text-center">
                  <button
                    type="button"
                    disabled={loadingMoreMsgs}
                    onClick={() => {
                      setLoadingMoreMsgs(true);
                      setMsgLimit((prev) => Math.min(500, prev + 50));
                    }}
                    className="inline-flex items-center gap-1 rounded-full border border-slate-200 bg-white px-3 py-1 text-[11px] text-slate-500 shadow-sm transition hover:border-indigo-300 hover:text-indigo-600 disabled:opacity-50"
                  >
                    {loadingMoreMsgs ? (
                      <Loader2 size={11} className="animate-spin" />
                    ) : (
                      <ChevronUp size={12} />
                    )}
                    加载更早的历史消息（当前显示 {messages.length} 条）
                  </button>
                </div>
              ) : null}
              {messages.length === 0 ? (
                <div className="mx-auto max-w-md rounded-2xl border border-dashed border-slate-200 bg-white/80 p-6 text-center">
                  <Bot size={24} className="mx-auto mb-2 text-indigo-500" />
                  <p className="text-xs font-medium text-slate-700">
                    输入 <span className="font-mono text-indigo-600">@Jase</span> 或{" "}
                    <span className="font-mono text-emerald-600">@晓诗</span> 开始指派任务
                  </p>
                  <p className="mt-1.5 text-[11px] leading-5 text-slate-500">
                    支持连续 @ 同一员工并行处理多个任务并按发送顺序展示结果，也支持一次 @ 多位数字员工串行接力（如 @Jase 开发建单后由 @晓诗 审查验证）。
                  </p>
                </div>
              ) : (
                (onlyFavorites ? matches : orderedMessages).map((msg) => {
                  const isUser = msg.senderType === "user";
                  const isSystem = msg.senderType === "system";
                  const emp = !isUser && !isSystem ? employeeMap.get(msg.senderId) : undefined;
                  const isRunning = msg.status === "running" || msg.status === "streaming";
                  const progressState = liveProgress[msg.id];

                  if (isUser) {
                    const msgAtts = msg.attachments ?? [];
                    const isQueued = queuedMessageIds.has(msg.id);
                    return (
                      <div key={msg.id} id={"ws-chat-msg-" + msg.id}
                      style={located === msg.id ? { outline: "2px solid #6366f1", outlineOffset: 4, borderRadius: 8 } : undefined}
                      className="flex flex-col items-end gap-1.5">
                        <div
                          onContextMenu={(event) => openMessageMenu(event, msg)}
                          className="max-w-[78%] cursor-context-menu rounded-2xl rounded-tr-sm bg-indigo-600 px-4 py-3 text-xs leading-6 text-white shadow-sm"
                          title="右键可复制、重新编辑或删除"
                        >
                          {msg.content ? (
                            <div className="whitespace-pre-wrap break-words">{msg.content}</div>
                          ) : null}
                          {msgAtts.length > 0 ? (
                            <div className={cn("flex flex-wrap gap-1.5", msg.content && "mt-2")}>
                              {msgAtts.map((att) => (
                                <button
                                  key={att.id}
                                  type="button"
                                  onClick={() => void openChatAttachment(msg.id, att)}
                                  className="inline-flex max-w-[220px] items-center gap-1.5 rounded-lg bg-white/15 px-2.5 py-1 text-[11px] text-white transition hover:bg-white/25"
                                  title={`点击预览：${att.name}`}
                                >
                                  {att.kind === "image" ? (
                                    <ImageIcon size={12} className="shrink-0" />
                                  ) : (
                                    <FileText size={12} className="shrink-0" />
                                  )}
                                  <span className="truncate">{att.name}</span>
                                </button>
                              ))}
                            </div>
                          ) : null}
                          <div className="mt-1.5 text-right text-[10px] text-indigo-200">
                            {msg.createdAt}
                          </div>
                        </div>
                        {messageActions(msg)}
                        {isQueued ? (
                          <div className="inline-flex items-center gap-2 rounded-full border border-amber-200 bg-amber-50 px-2.5 py-0.5 text-[11px] text-amber-700">
                            <Loader2 size={10} className="animate-spin" />
                            <span>同目录写操作排队中，等待前序任务释放目录…</span>
                            <button
                              type="button"
                              onClick={() => void handleCancelQueued(msg.id)}
                              className="font-medium text-rose-600 hover:underline"
                            >
                              取消排队
                            </button>
                          </div>
                        ) : null}
                      </div>
                    );
                  }

                  if (isSystem) {
                    return (
                      <div key={msg.id} id={"ws-chat-msg-" + msg.id}
                      style={located === msg.id ? { outline: "2px solid #6366f1", outlineOffset: 4, borderRadius: 8 } : undefined}
                      className="flex justify-center">
                        <div className="max-w-[80%] rounded-full border border-slate-200 bg-white/90 px-3.5 py-1.5 text-center text-[11px] text-slate-500 shadow-sm">
                          {msg.content}
                          {messageActions(msg)}
                        </div>
                      </div>
                    );
                  }

                  return (
                    <div key={msg.id} id={"ws-chat-msg-" + msg.id}
                      style={located === msg.id ? { outline: "2px solid #6366f1", outlineOffset: 4, borderRadius: 8 } : undefined}
                      className="flex items-start gap-2.5">
                      <div
                        className={cn(
                          "mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-xl text-xs font-semibold text-white shadow-sm",
                          empBg(emp?.avatarColor),
                        )}
                      >
                        {(emp?.name ?? "AI").slice(0, 1).toUpperCase()}
                      </div>
                      <div className="min-w-0 max-w-[94%] flex-1">
                        <div className="mb-1 flex flex-wrap items-center gap-2">
                          <span className="text-xs font-semibold text-slate-800">
                            {emp?.name ?? "数字员工"}
                          </span>
                          {emp?.handle ? (
                            <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] text-slate-500">
                              @{emp.handle}
                            </span>
                          ) : null}
                          {emp?.role ? (
                            <span className="text-[11px] text-slate-400">{emp.role}</span>
                          ) : null}
                          <span className="text-[10px] text-slate-400">{msg.createdAt}</span>
                          {isRunning ? (
                            <span className="inline-flex items-center gap-1 rounded-full bg-indigo-50 px-2 py-0.5 text-[10px] font-medium text-indigo-600">
                              <Loader2 size={10} className="animate-spin" /> 执行中
                            </span>
                          ) : msg.status === "failed" ? (
                            <span className="rounded-full bg-rose-50 px-2 py-0.5 text-[10px] font-medium text-rose-600">
                              执行失败
                            </span>
                          ) : msg.status === "cancelled" ? (
                            <span className="rounded-full bg-slate-100 px-2 py-0.5 text-[10px] text-slate-500">
                              已中止
                            </span>
                          ) : null}
                        </div>

                        <div className="min-w-0 rounded-2xl rounded-tl-sm border border-slate-200 bg-white px-4 py-3 shadow-card">
                          {isRunning ? (
                            <ChatExecutionProgress
                              state={progressState}
                              aborting={abortingIds.has(msg.id)}
                              onAbort={() => void handleAbort(msg.id)}
                            />
                          ) : (
                            <MarkdownView
                              content={msg.content || "（无正文）"}
                              compact
                            />
                          )}

                          {/* 关联 WorkSinan 任务卡片 */}
                          {msg.linkedTaskIds.length > 0 ? (
                            <div className="mt-3 flex flex-wrap items-center gap-1.5 border-t border-slate-100 pt-2.5">
                              <span className="text-[11px] text-slate-400">关联任务：</span>
                              {msg.linkedTaskIds.map((tid) => (
                                <button
                                  key={tid}
                                  type="button"
                                  onClick={() => onNavigateToTasks?.(tid)}
                                  className="inline-flex items-center gap-1 rounded-md border border-indigo-200 bg-indigo-50/70 px-2 py-0.5 font-mono text-[11px] text-indigo-700 transition hover:bg-indigo-100"
                                  title="前往任务工作台查看详情"
                                >
                                  {tid.slice(0, 8)}
                                  <ExternalLink size={10} />
                                </button>
                              ))}
                            </div>
                          ) : null}

                          {/* 底部快捷操作栏（隐藏原始工具调用 JSON，详情统一在运行日志查看） */}
                          {!isRunning && msg.senderType === "employee" ? (
                            <div className="mt-2.5 flex flex-wrap items-center justify-end gap-1 border-t border-slate-100 pt-2 text-[11px] text-slate-400">
                              {messageActions(msg)}
                              {msg.content.trim() ? (
                                <button
                                  type="button"
                                  onClick={() => void handleCopyMessage(msg)}
                                  className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-slate-500 hover:bg-slate-100 hover:text-indigo-600"
                                  title="复制本条回复全文"
                                >
                                  <Copy size={11} /> 复制
                                </button>
                              ) : null}
                              {msg.status === "done" && msg.content.trim() ? (
                                <>
                                  <button
                                    type="button"
                                    onClick={() => openSaveKnowledgeModal(msg)}
                                    className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-slate-500 hover:bg-slate-100 hover:text-indigo-600"
                                    title="将本条回复沉淀为知识库文档"
                                  >
                                    <BookPlus size={11} /> 沉淀知识库
                                  </button>
                                  {!projects.length && activeGroup.defaultWorkDir ? (
                                    <button
                                      type="button"
                                      onClick={() => void handleSaveToProjectMemory(msg)}
                                      className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-slate-500 hover:bg-slate-100 hover:text-emerald-600"
                                      title="将本条结论追加到项目 MEMORY.md"
                                    >
                                      <Brain size={11} /> 记入记忆卡
                                    </button>
                                  ) : null}
                                </>
                              ) : null}
                              <button
                                type="button"
                                onClick={() => void openMessageLog(msg)}
                                className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-slate-500 hover:bg-slate-100 hover:text-indigo-600"
                              >
                                <Terminal size={11} /> 运行日志
                              </button>
                            </div>
                          ) : null}
                        </div>
                      </div>
                    </div>
                  );
                })
              )}
              <div ref={messagesEndRef} />
            </div>

            {/* 底部输入区（支持粘贴截图 / 拖拽文件 / 选择附件） */}
            <div
              className="relative border-t border-slate-200 bg-white px-5 py-3"
              onDragOver={(e) => {
                e.preventDefault();
                setDragActive(true);
              }}
              onDragLeave={() => setDragActive(false)}
              onDrop={handleComposerDrop}
            >
              {dragActive ? (
                <div className="pointer-events-none absolute inset-2 z-30 flex items-center justify-center rounded-xl border-2 border-dashed border-indigo-400 bg-indigo-50/90 text-xs font-medium text-indigo-700">
                  松手即可将图片或文档添加为消息附件
                </div>
              ) : null}
              {/* @ 联想浮层 */}
              {mentionQuery !== null && mentionOptions.length > 0 ? (
                <div className="absolute bottom-full left-5 z-20 mb-2 w-72 overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xl">
                  <div className="border-b border-slate-100 px-3 py-1.5 text-[10px] font-medium text-slate-400">
                    搜索岗位、技能或姓名（↑↓ 选择，Enter 确认）
                  </div>
                  <div className="max-h-56 overflow-y-auto p-1">
                    {mentionOptions.map((opt, idx) => (
                      <button
                        key={opt.key}
                        type="button"
                        onMouseDown={(e) => {
                          e.preventDefault();
                          insertAtHandle(opt.handle);
                        }}
                        className={cn(
                          "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition",
                          idx === mentionIndex ? "bg-indigo-50 text-indigo-900" : "hover:bg-slate-50",
                        )}
                      >
                        <span
                          className={cn(
                            "flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-[11px] font-semibold text-white",
                            empBg(opt.color),
                          )}
                        >
                          {opt.name.slice(0, 1).toUpperCase()}
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span className="truncate text-xs font-medium">{opt.name}</span>
                            <span className="font-mono text-[10px] text-indigo-600">
                              @{opt.handle}
                            </span>
                          </div>
                          <p className="truncate text-[10px] text-slate-500" title={opt.role}>{opt.role}</p>
                        </div>
                      </button>
                    ))}
                  </div>
                </div>
              ) : null}

              {/* 重新编辑消息提示条 */}
              {editingMessageId ? (
                <div className="mb-2 flex items-center gap-2 rounded-lg border border-indigo-200 bg-indigo-50/80 px-3 py-2 text-[11px] text-indigo-700">
                  <Pencil size={12} className="shrink-0" />
                  <span className="min-w-0 flex-1 leading-5">
                    正在重新编辑已发送的消息；发送后将替换原消息并重新触发被 @
                    的员工，原消息对应的回复会被移除。
                  </span>
                  <button
                    type="button"
                    onClick={cancelEditingMessage}
                    className="inline-flex shrink-0 items-center gap-1 rounded-md border border-indigo-200 bg-white px-2 py-1 text-[11px] text-indigo-600 transition hover:bg-indigo-100"
                  >
                    <X size={11} /> 取消编辑
                  </button>
                </div>
              ) : null}

              {/* 快捷 @ 与附件/目录栏 */}
              <div className="mb-2 flex flex-wrap items-center gap-1.5">
                {activeMembers
                  .filter((e) => e.enabled)
                  .map((emp) => (
                    <button
                      key={emp.id}
                      type="button"
                      onClick={() => insertAtHandle(emp.handle)}
                      className="inline-flex items-center gap-1 rounded-full border border-slate-200 bg-slate-50 px-2.5 py-0.5 text-[11px] text-slate-600 transition hover:border-indigo-300 hover:bg-indigo-50 hover:text-indigo-700"
                    >
                      <AtSign size={10} />
                      {emp.handle}
                    </button>
                  ))}
                <div className="ml-auto flex items-center gap-1">
                  <button
                    type="button"
                    onClick={() => void pickChatAttachments()}
                    disabled={editingMessageId !== null}
                    className={cn(
                      "inline-flex items-center gap-1 rounded-lg px-2 py-0.5 text-[11px] text-slate-500 transition hover:bg-slate-100 hover:text-indigo-600",
                      editingMessageId !== null && "cursor-not-allowed opacity-40 hover:bg-transparent",
                    )}
                    title={
                      editingMessageId !== null
                        ? "重新编辑消息时暂不支持新增附件"
                        : "选择图片、PDF、Word、Excel、CSV 或代码文件（也可直接粘贴截图或拖拽）"
                    }
                  >
                    <Paperclip size={12} /> 添加附件
                  </button>
                  <button
                    type="button"
                    onClick={() => void insertLocalDirIntoDraft()}
                    className="inline-flex items-center gap-1 rounded-lg px-2 py-0.5 text-[11px] text-slate-500 transition hover:bg-slate-100 hover:text-indigo-600"
                    title="选择本地目录路径插入消息"
                  >
                    <FolderOpen size={12} /> 插入本地目录
                  </button>
                </div>
              </div>

              {/* 待发送附件预览条 */}
              {pendingAttachments.length > 0 ? (
                <div className="mb-2 flex flex-wrap items-center gap-1.5">
                  {pendingAttachments.map((item) => (
                    <span
                      key={item.key}
                      className="inline-flex max-w-[220px] items-center gap-1.5 rounded-lg border border-indigo-200 bg-indigo-50/70 px-2 py-1 text-[11px] text-indigo-800"
                    >
                      {item.preview ? (
                        <img
                          src={item.preview}
                          alt={item.name}
                          className="h-5 w-5 shrink-0 rounded object-cover"
                        />
                      ) : (
                        <FileText size={12} className="shrink-0 text-indigo-500" />
                      )}
                      <span className="truncate" title={item.name}>
                        {item.name}
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          setPendingAttachments((prev) => prev.filter((p) => p.key !== item.key))
                        }
                        className="shrink-0 rounded p-0.5 text-indigo-400 hover:bg-indigo-100 hover:text-indigo-700"
                        title="移除附件"
                      >
                        <X size={11} />
                      </button>
                    </span>
                  ))}
                </div>
              ) : null}

              <div
                onMouseDown={startResizeComposer}
                onDoubleClick={() => {
                  setComposerHeight(88);
                  window.localStorage.setItem("ws.chat.composerHeight", "88");
                }}
                title="上下拖拽调整输入框高度（双击恢复默认）"
                className="group -mt-1 mb-1.5 flex h-2.5 cursor-ns-resize items-center justify-center"
              >
                <span className="h-1 w-10 rounded-full bg-slate-200 transition group-hover:bg-indigo-400" />
              </div>
              <div className="flex items-end gap-2">
                <textarea
                  disabled={activeTopic?.archived}
                  ref={inputRef}
                  value={draft}
                  onChange={(e) => handleDraftChange(e.target.value, e.target.selectionStart)}
                  onKeyDown={handleKeyDown}
                  onPaste={handleDraftPaste}
                  style={{ height: `${composerHeight}px` }}
                  placeholder={
                    editingMessageId
                      ? "编辑消息内容后按 Enter 重新发送（Shift+Enter 换行）…"
                      : "输入指令并 @员工名（支持粘贴截图 / 拖拽 PDF、Word、Excel、图片；Enter 发送，Shift+Enter 换行）…"
                  }
                  className="flex-1 resize-none overflow-y-auto rounded-xl border border-slate-200 bg-slate-50 px-3.5 py-2.5 text-xs leading-5 text-slate-800 outline-none transition placeholder:text-slate-400 focus:border-indigo-400 focus:bg-white focus:ring-2 focus:ring-indigo-100"
                />
                <PrimaryButton
                  onClick={() => void handleSend()}
                  disabled={
                    sending || activeTopic?.archived ||
                    (editingMessageId
                      ? !draft.trim()
                      : !draft.trim() && pendingAttachments.length === 0)
                  }
                  className="h-10 px-4"
                >
                  {sending ? <Loader2 size={14} className="animate-spin" /> : <Send size={14} />}
                  发送
                </PrimaryButton>
              </div>
              {groupDraft.status && <p className="mt-1 text-xs text-slate-500" role="status">{groupDraft.status}</p>}
            </div>
          </>
        )}
      </section>

      {/* 右侧群信息面板 */}
      {forwarding && activeTopic && !activeTopic.archived && activeTopic.id === forwarding.topicId && (
        <ChatForwardModal message={forwarding} source={activeTopic} groups={groups}
          notify={notify} onClose={() => setForwarding(null)} />
      )}
      {activeGroup && showInspector ? (
        <aside className="absolute inset-y-0 right-0 z-30 flex w-64 shrink-0 flex-col border-l border-slate-200 bg-white shadow-xl xl:static xl:shadow-none">
          <div className="border-b border-slate-100 px-4 py-3.5">
            <button type="button" className="float-right xl:hidden" aria-label="关闭群组信息" onClick={() => setShowInspector(false)}><X size={16} /></button>
            <h3 className="text-xs font-semibold text-slate-800">群组信息</h3>
          </div>
          <div className="flex-1 space-y-5 overflow-y-auto p-4">
            <div>
              <p className="mb-2 text-[11px] font-medium text-slate-500">
                群成员（点击快捷 @）
              </p>
              <div className="space-y-1.5">
                {activeMembers.map((emp) => (
                  <button
                    key={emp.id}
                    type="button"
                    onClick={() => insertAtHandle(emp.handle)}
                    className="flex w-full items-center gap-2.5 rounded-xl border border-slate-100 px-2.5 py-2 text-left transition hover:border-indigo-200 hover:bg-indigo-50/50"
                  >
                    <span
                      className={cn(
                        "flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-[11px] font-semibold text-white",
                        empBg(emp.avatarColor),
                      )}
                    >
                      {emp.name.slice(0, 1).toUpperCase()}
                    </span>
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-xs font-medium text-slate-800">
                        {emp.name}{" "}
                        <span className="font-mono text-[10px] text-indigo-600">
                          @{emp.handle}
                        </span>
                      </p>
                      <p className="truncate text-[10px] text-slate-500" title={employeeSummary(emp)}>{employeeSummary(emp)}</p>
                    </div>
                  </button>
                ))}
              </div>
            </div>

            <div>
              <div className="mb-2 flex items-center justify-between">
                <p className="flex items-center gap-1 text-[11px] font-medium text-slate-500">
                  <Target size={12} className="text-indigo-500" /> 长期目标（自主站会）
                </p>
                <button
                  type="button"
                  onClick={openCreateGoalModal}
                  className="inline-flex items-center gap-0.5 rounded-md bg-indigo-50 px-1.5 py-0.5 text-[10px] font-medium text-indigo-600 transition hover:bg-indigo-100"
                >
                  <Plus size={10} /> 新建
                </button>
              </div>
              {goals.length === 0 ? (
                <div className="rounded-xl border border-dashed border-slate-200 bg-slate-50/70 p-3 text-center">
                  <p className="text-[11px] text-slate-500">
                    设定长期目标后，AI 团队将按日/定期巡检并自主 @ 同事协作推进。
                  </p>
                  <button
                    type="button"
                    onClick={openCreateGoalModal}
                    className="mt-2 inline-flex items-center gap-1 rounded-lg bg-white px-2.5 py-1 text-[11px] font-medium text-indigo-600 shadow-xs ring-1 ring-slate-200 transition hover:bg-indigo-50"
                  >
                    <Plus size={11} /> 设定第一个长期目标
                  </button>
                </div>
              ) : (
                <div className="space-y-2">
                  {goals.map((goal) => {
                    const owner = employeeMap.get(goal.ownerEmployeeId);
                    const scheduleLabel =
                      goal.scheduleKind === "daily"
                        ? `每日 ${goal.scheduleValue}`
                        : goal.scheduleKind === "weekly"
                          ? `每周 ${goal.scheduleValue}`
                          : `每 ${goal.scheduleValue} 分钟`;
                    const statusMeta =
                      goal.status === "active"
                        ? { label: "进行中", cls: "bg-emerald-50 text-emerald-700" }
                        : goal.status === "paused"
                          ? { label: "已暂停", cls: "bg-amber-50 text-amber-700" }
                          : { label: "已完成", cls: "bg-slate-100 text-slate-600" };
                    return (
                      <div
                        key={goal.id}
                        className="rounded-xl border border-slate-200/90 bg-slate-50/60 p-2.5"
                      >
                        <div className="flex items-start justify-between gap-1.5">
                          <p className="line-clamp-2 text-xs font-semibold text-slate-800">
                            {goal.title}
                          </p>
                          <span
                            className={cn(
                              "shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-medium",
                              statusMeta.cls,
                            )}
                          >
                            {statusMeta.label}
                          </span>
                        </div>
                        <p className="mt-1 text-[10px] text-slate-500">
                          牵头人：{owner ? `${owner.name} (@${owner.handle})` : "未指定"}{goal.status === "active" && ` · ${scheduleLabel}`}
                        </p>
                        <p className="mt-0.5 text-[10px] text-slate-500">
                          {goal.totalTokenBudget != null
                            ? `累计 ${(goal.totalTokensUsed ?? 0).toLocaleString()} / ${goal.totalTokenBudget.toLocaleString()} Token`
                            : `今日协作 ${goal.turnsUsedToday}/${goal.dailyTurnBudget} 轮`} · 单轮 ≤{goal.maxHops} 跳
                        </p>
                        {goal.currentState ? (
                          <p className="mt-1.5 line-clamp-3 whitespace-pre-wrap rounded-lg bg-white px-2 py-1.5 text-[10px] leading-4 text-slate-600 ring-1 ring-slate-100">
                            {goal.currentState}
                          </p>
                        ) : null}
                        <div className="mt-2 flex flex-wrap items-center gap-1">
                          <GoalDeliveriesButton goal={goal} className="flex-1 whitespace-nowrap bg-indigo-600 px-2 py-1 text-[10px] text-white hover:bg-indigo-700" />
                          {canHoldStandup(goal) && (
                            <button
                              title={standupHint}
                              type="button"
                              onClick={() => void handleRunGoalNow(goal)}
                              disabled={runningGoalId === goal.id}
                              className="inline-flex flex-1 items-center justify-center gap-1 rounded-lg bg-indigo-600 px-2 py-1 text-[10px] font-medium text-white transition hover:bg-indigo-700 disabled:opacity-60"
                            >
                              {runningGoalId === goal.id ? (
                                <Loader2 size={10} className="animate-spin" />
                              ) : (
                                <Play size={10} />
                              )}
                              立即站会
                            </button>
                          )}
                          {(goal.status === "active" || goal.status === "paused") && (
                            <button
                              type="button"
                              title={goal.status === "active" ? "暂停自动巡检" : "恢复自动巡检"}
                              onClick={() => void handleToggleGoalStatus(goal)}
                              className="rounded-lg border border-slate-200 bg-white p-1 text-slate-500 transition hover:bg-slate-100 hover:text-slate-700"
                            >
                              {goal.status === "active" ? <Pause size={11} /> : <Play size={11} />}
                            </button>
                          )}
                          <button
                            type="button"
                            title="编辑目标"
                            onClick={() => openEditGoalModal(goal)}
                            className="rounded-lg border border-slate-200 bg-white p-1 text-slate-500 transition hover:bg-slate-100 hover:text-slate-700"
                          >
                            <Pencil size={11} />
                          </button>
                          <button
                            type="button"
                            title="删除目标"
                            onClick={() => void handleDeleteGoal(goal)}
                            className="rounded-lg border border-slate-200 bg-white p-1 text-slate-400 transition hover:border-rose-200 hover:bg-rose-50 hover:text-rose-600"
                          >
                            <Trash2 size={11} />
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>

            <div>
              <p className="mb-1.5 text-[11px] font-medium text-slate-500">默认项目目录</p>
              <p className="break-all rounded-lg bg-slate-50 p-2.5 font-mono text-[11px] text-slate-600">
                {workDir || "未绑定工作目录"}
              </p>
            </div>

            <div>
              <p className="mb-1.5 text-[11px] font-medium text-slate-500">上下文记忆窗口</p>
              <p className="rounded-lg bg-slate-50 px-2.5 py-2 text-[11px] text-slate-600">
                每次 @ 携带最近 <span className="font-semibold text-indigo-600">{activeGroup.contextMessageLimit || 15}</span> 条群聊记录
              </p>
            </div>

            {recentLinkedTasks.length > 0 ? (
              <div>
                <p className="mb-2 text-[11px] font-medium text-slate-500">
                  近期关联任务
                </p>
                <div className="space-y-1.5">
                  {recentLinkedTasks.map((tid) => (
                    <button
                      key={tid}
                      type="button"
                      onClick={() => onNavigateToTasks?.(tid)}
                      className="flex w-full items-center justify-between rounded-lg border border-slate-200 px-2.5 py-1.5 font-mono text-[11px] text-slate-600 transition hover:border-indigo-300 hover:text-indigo-600"
                    >
                      <span className="truncate">{tid.slice(0, 13)}…</span>
                      <ExternalLink size={11} />
                    </button>
                  ))}
                </div>
              </div>
            ) : null}
          </div>
        </aside>
      ) : null}

      {/* 新建 / 编辑群组弹窗 */}
      <Modal
        open={groupModalOpen}
        onClose={() => setGroupModalOpen(false)}
        title={editingGroup ? `群组设置 · ${editingGroup.name}` : "新建聊天群组"}
        description="配置群成员与默认本地项目目录，群内所有数字员工可共享该上下文"
        width="max-w-xl"
        footer={
          <>
            <SecondaryButton onClick={() => setGroupModalOpen(false)}>取消</SecondaryButton>
            <PrimaryButton onClick={() => void handleSaveGroup()} disabled={savingGroup}>
              {savingGroup ? "保存中…" : editingGroup ? "保存设置" : "创建群组"}
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-4">
          <Field label="群组名称">
            <input
              value={groupForm.name}
              onChange={(e) => setGroupForm((p) => ({ ...p, name: e.target.value }))}
              placeholder="例如：WorkSinan 研发与审查群"
              className={inputClass}
            />
          </Field>
          <Field label="群组说明（可选）">
            <input
              value={groupForm.description}
              onChange={(e) => setGroupForm((p) => ({ ...p, description: e.target.value }))}
              placeholder="描述该群组负责的项目或协作分工"
              className={inputClass}
            />
          </Field>
          <Field label="默认本地项目目录（可选）" hint="数字员工默认在此目录下读写代码与执行测试">
            <div className="flex gap-2">
              <input
                value={groupForm.defaultWorkDir}
                onChange={(e) => setGroupForm((p) => ({ ...p, defaultWorkDir: e.target.value }))}
                placeholder="/Users/mac/project"
                className={inputClass}
              />
              <SecondaryButton onClick={() => void pickGroupWorkDir()} className="shrink-0">
                <FolderOpen size={13} /> 选择
              </SecondaryButton>
            </div>
          </Field>
          <div>
            <p className="mb-2 text-xs font-medium text-slate-600">选择群成员 · {groupForm.memberIds.length || "全部启用员工"}</p>
            <input className={cn(inputClass, "mb-2")} value={memberSearch} aria-label="搜索群成员"
              placeholder="按部门、姓名、技能或交付物筛选，已选成员保留" onChange={e => setMemberSearch(e.target.value)} />
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {employees.filter(emp => matchesEmployee(emp, memberSearch)).map((emp) => {
                const checked = groupForm.memberIds.includes(emp.id);
                return (
                  <label
                    key={emp.id}
                    className={cn(
                      "flex cursor-pointer items-center gap-2.5 rounded-xl border px-3 py-2 transition",
                      checked
                        ? "border-indigo-300 bg-indigo-50/70"
                        : "border-slate-200 bg-white hover:bg-slate-50",
                    )}
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={(e) => {
                        const next = e.target.checked
                          ? [...groupForm.memberIds, emp.id]
                          : groupForm.memberIds.filter((id) => id !== emp.id);
                        setGroupForm((p) => ({ ...p, memberIds: next }));
                      }}
                      className="rounded border-slate-300 text-indigo-600"
                    />
                    <span
                      className={cn(
                        "flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-[11px] font-semibold text-white",
                        empBg(emp.avatarColor),
                      )}
                    >
                      {emp.name.slice(0, 1).toUpperCase()}
                    </span>
                    <div className="min-w-0">
                      <p className="truncate text-xs font-medium text-slate-800">
                        {emp.name} <span className="font-mono text-[10px] text-indigo-600">@{emp.handle}</span>
                      </p>
                      <p className="truncate text-[10px] text-slate-500" title={employeeSummary(emp)}>{employeeSummary(emp)}</p>
                    </div>
                  </label>
                );
              })}
            </div>
          </div>
          <Field
            label="携带历史上下文条数（1–100）"
            hint="每次 @ 数字员工时自动注入的最近群聊消息数"
          >
            <div className="flex items-center gap-2">
              <input
                type="number"
                min={1}
                max={100}
                value={groupForm.contextMessageLimit}
                onChange={(e) =>
                  setGroupForm((p) => ({
                    ...p,
                    contextMessageLimit: Math.max(1, Math.min(100, Number(e.target.value) || 15)),
                  }))
                }
                className={cn(inputClass, "w-28")}
              />
              <div className="flex flex-wrap gap-1">
                {[10, 15, 30, 50].map((n) => (
                  <button
                    key={n}
                    type="button"
                    onClick={() => setGroupForm((p) => ({ ...p, contextMessageLimit: n }))}
                    className={cn(
                      "rounded-md border px-2 py-1 text-[11px] transition",
                      groupForm.contextMessageLimit === n
                        ? "border-indigo-300 bg-indigo-50 font-medium text-indigo-700"
                        : "border-slate-200 bg-white text-slate-500 hover:bg-slate-50",
                    )}
                  >
                    {n} 条
                  </button>
                ))}
              </div>
            </div>
          </Field>
          <Toggle
            checked={groupForm.pinned}
            onChange={(v) => setGroupForm((p) => ({ ...p, pinned: v }))}
            label="置顶该群组"
          />
        </div>
      </Modal>

      {/* 一键沉淀知识库弹窗 */}
      <Modal
        open={knowledgeModal !== null}
        onClose={() => setKnowledgeModal(null)}
        title="一键沉淀至知识库"
        description={
          knowledgeModal?.messageIds
            ? "将选中的对话整理为 Markdown 文档写入知识库并同步 FTS5 索引"
            : `将当前群最近 ${activeGroup?.contextMessageLimit || 15} 条对话沉淀为知识库文档`
        }
        width="max-w-lg"
        footer={
          <>
            <SecondaryButton onClick={() => setKnowledgeModal(null)}>取消</SecondaryButton>
            <PrimaryButton
              onClick={() => void handleConfirmSaveKnowledge()}
              disabled={savingKnowledge}
            >
              {savingKnowledge ? "沉淀中…" : "确认沉淀"}
            </PrimaryButton>
          </>
        }
      >
        {knowledgeModal ? (
          <form
            className="space-y-4"
            onSubmit={(e) => {
              e.preventDefault();
              void handleConfirmSaveKnowledge();
            }}
          >
            <Field label="知识库文档标题">
              <input
                autoFocus
                value={knowledgeModal.title}
                onChange={(e) =>
                  setKnowledgeModal((prev) => (prev ? { ...prev, title: e.target.value } : null))
                }
                className={inputClass}
              />
            </Field>
            <Field label="标签（逗号分隔）">
              <input
                value={knowledgeModal.tagsText}
                onChange={(e) =>
                  setKnowledgeModal((prev) =>
                    prev ? { ...prev, tagsText: e.target.value } : null,
                  )
                }
                placeholder="例如：群聊沉淀, 架构决策"
                className={inputClass}
              />
            </Field>
          </form>
        ) : null}
      </Modal>

      {/* 运行日志查看弹窗 */}
      <Modal
        open={logModal !== null}
        onClose={() => setLogModal(null)}
        title={logModal?.title ?? "运行日志"}
        width="max-w-3xl"
      >
        <pre className="max-h-[60vh] overflow-auto rounded-xl bg-slate-950 p-4 font-mono text-[11px] leading-5 text-slate-200">
          {logModal?.content}
        </pre>
      </Modal>

      <PlaybookModal
        open={distillDraft !== null}
        onClose={() => setDistillDraft(null)}
        initialDraft={distillDraft}
        notify={notify}
        onCreated={() => {
          notify("SOP 流水线已就绪，可前往任务工作台查看进展", "success");
        }}
      />

      {/* 附件预览弹窗 */}
      <Modal
        open={previewModal !== null}
        onClose={() => setPreviewModal(null)}
        title={previewModal?.name ?? "附件预览"}
        width="max-w-3xl"
      >
        {previewModal?.kind === "image" ? (
          <div className="flex max-h-[65vh] items-center justify-center overflow-auto rounded-xl bg-slate-100 p-3">
            <img
              src={previewModal.content}
              alt={previewModal.name}
              className="max-h-[60vh] max-w-full rounded-lg object-contain"
            />
          </div>
        ) : (
          <pre className="max-h-[60vh] overflow-auto whitespace-pre-wrap break-words rounded-xl bg-slate-950 p-4 font-mono text-[11px] leading-5 text-slate-200">
            {previewModal?.content}
          </pre>
        )}
      </Modal>

      {goalModalOpen && !editingGoal && (
        <NewGoalModal groups={groups} employees={employees} fixedProject={activeTopic?.projectId} fixedGroup={activeGroupId ?? undefined}
          onClose={() => setGoalModalOpen(false)}
          onCreated={() => {
            setGoalModalOpen(false);
            notify("已生成分工草案，请到长期目标核对并批准", "success");
            void loadGoals(activeGroupId);
          }}
        />
      )}
      <Modal
        open={goalModalOpen && !!editingGoal}
        onClose={() => setGoalModalOpen(false)}
        title={`编辑长期目标 · ${editingGoal?.title}`}
        description="修改目标范围或预算需重新审批。已计入的用量会保留。"
        width="max-w-xl"
        footer={
          <>
            <SecondaryButton onClick={() => setGoalModalOpen(false)}>取消</SecondaryButton>
            <PrimaryButton onClick={() => void handleSaveGoal()} disabled={savingGoal}>
              {savingGoal ? "保存中…" : "保存目标"}
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-3.5">
          <Field label="目标标题">
            <input
              value={goalForm.title}
              onChange={(e) => setGoalForm((p) => ({ ...p, title: e.target.value }))}
              placeholder="例如：持续推进 v0.4 发布与自动化回归测试"
              className={inputClass}
            />
          </Field>
          <Field label="目标说明与背景（可选）">
            <textarea
              rows={2}
              value={goalForm.description}
              onChange={(e) => setGoalForm((p) => ({ ...p, description: e.target.value }))}
              placeholder="告诉团队这个目标要解决什么问题、重点关注哪些模块"
              className={inputClass}
            />
          </Field>
          <Field label="完成验收标准（可选）">
            <input
              value={goalForm.successCriteria}
              onChange={(e) => setGoalForm((p) => ({ ...p, successCriteria: e.target.value }))}
              placeholder="例如：核心接口单测覆盖率 ≥85%，无高优 Bug"
              className={inputClass}
            />
          </Field>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="站会牵头负责人（Owner）">
              <select
                value={goalForm.ownerEmployeeId}
                onChange={(e) => setGoalForm((p) => ({ ...p, ownerEmployeeId: e.target.value }))}
                className={inputClass}
              >
                {activeMembers.map((emp) => (
                  <option key={emp.id} value={emp.id}>
                    {emp.name} (@{emp.handle})
                  </option>
                ))}
              </select>
            </Field>
            <Field label="目标状态">
              <select
                value={goalForm.status}
                onChange={(e) =>
                  setGoalForm((p) => ({
                    ...p,
                    status: e.target.value as "active" | "paused" | "completed" | "archived",
                  }))
                }
                className={inputClass}
              >
                <option value="active">进行中（自动巡检）</option>
                <option value="paused">已暂停</option>
              </select>
            </Field>
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="巡检周期类型">
              <select
                value={goalForm.scheduleKind}
                onChange={(e) =>
                  setGoalForm((p) => ({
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
              label="巡检时间 / 间隔"
              hint={
                goalForm.scheduleKind === "daily"
                  ? "格式 HH:MM，如 09:30"
                  : goalForm.scheduleKind === "weekly"
                    ? "格式 MON 09:30"
                    : "正整数分钟，如 240"
              }
            >
              <input
                value={goalForm.scheduleValue}
                onChange={(e) => setGoalForm((p) => ({ ...p, scheduleValue: e.target.value }))}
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
                value={goalForm.maxHops}
                onChange={(e) =>
                  setGoalForm((p) => ({ ...p, maxHops: Number(e.target.value) || 3 }))
                }
                className={inputClass}
              />
            </Field>
            {goalForm.totalTokenBudget != null ? (
              <Field label="目标总预算（Token）" hint={`已用 ${(editingGoal?.totalTokensUsed ?? 0).toLocaleString()}`}>
                <input type="number" min={1} className={inputClass} value={goalForm.totalTokenBudget || ""}
                  onChange={e => setGoalForm(p => ({ ...p, totalTokenBudget: Number(e.target.value) }))} />
              </Field>
            ) : (<>
            <Field label="每日最大自主协作轮次" hint="防烧额度护栏（建议 6~15）">
              <input
                type="number"
                min={1}
                max={50}
                value={goalForm.dailyTurnBudget}
                onChange={(e) =>
                  setGoalForm((p) => ({ ...p, dailyTurnBudget: Number(e.target.value) || 8 }))
                }
                className={inputClass}
              />
            </Field>
            </>)}
          </div>
          <Field label="当前进展与阻塞看板（AI 每次站会可自动更新）">
            <textarea
              rows={3}
              value={goalForm.currentState}
              onChange={(e) => setGoalForm((p) => ({ ...p, currentState: e.target.value }))}
              placeholder="留空则由首次站会建立基线；也可手动填写当前阶段、阻塞点与下一步"
              className={inputClass}
            />
          </Field>
        </div>
      </Modal>

      {/* 用户消息右键菜单（Portal 到 document.body，避免受 .ws-main-stage 的 backdrop-filter 影响 fixed 定位基准） */}
      {messageMenu
        ? createPortal(
            <div
              className="fixed z-50 w-40 overflow-hidden rounded-xl border border-slate-200 bg-white py-1 text-xs shadow-xl shadow-slate-900/10"
              style={{ left: messageMenu.x, top: messageMenu.y }}
              onClick={(event) => event.stopPropagation()}
              onContextMenu={(event) => event.preventDefault()}
            >
              <button
                type="button"
                onClick={() => void handleCopyMessage(messageMenu.message)}
                className="flex w-full items-center gap-2 px-3 py-2 text-left text-slate-700 transition hover:bg-slate-50"
              >
                <Copy size={13} className="text-slate-400" /> 复制内容
              </button>
              <button
                type="button"
                onClick={() => handleStartEditMessage(messageMenu.message)}
                className="flex w-full items-center gap-2 px-3 py-2 text-left text-slate-700 transition hover:bg-slate-50"
              >
                <Pencil size={13} className="text-slate-400" /> 重新编辑
              </button>
              <button
                type="button"
                onClick={() => void handleDeleteMessage(messageMenu.message)}
                className="flex w-full items-center gap-2 px-3 py-2 text-left text-rose-600 transition hover:bg-rose-50"
              >
                <Trash2 size={13} /> 删除消息
              </button>
            </div>,
            document.body,
          )
        : null}
    </div>
  );
}
