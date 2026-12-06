import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  AtSign,
  BookPlus,
  Bot,
  Brain,
  ChevronUp,
  ExternalLink,
  FolderOpen,
  Info,
  Loader2,
  MessageSquare,
  Pencil,
  Pin,
  Plus,
  Send,
  Square,
  Terminal,
  Trash2,
  Users,
} from "lucide-react";
import { api } from "../lib/api";
import { useConfirm } from "../lib/confirm";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  ChatGroup,
  ChatGroupInput,
  ChatMessage,
  DigitalEmployee,
  ToastTone,
} from "../lib/types";
import { cn, errText } from "../lib/utils";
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

interface ChunkEvent {
  groupId: string;
  messageId: string;
  line: string;
}

export default function ChatGroupsView({
  notify,
  onNavigateToTasks,
}: {
  notify: (message: string, tone?: ToastTone) => void;
  onNavigateToTasks?: () => void;
}) {
  const confirm = useConfirm();
  const [groups, setGroups] = useState<ChatGroup[]>([]);
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [activeGroupId, setActiveGroupId] = useState<string | null>(null);
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [msgLimit, setMsgLimit] = useState(50);
  const [loadingMoreMsgs, setLoadingMoreMsgs] = useState(false);
  const [liveLogs, setLiveLogs] = useState<Record<string, string[]>>({});
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [showInspector, setShowInspector] = useState(true);

  // @ 联想菜单状态
  const [mentionQuery, setMentionQuery] = useState<string | null>(null);
  const [mentionIndex, setMentionIndex] = useState(0);

  // 群组编辑弹窗
  const [groupModalOpen, setGroupModalOpen] = useState(false);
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

  // 日志查看弹窗
  const [logModal, setLogModal] = useState<{ title: string; content: string } | null>(null);

  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const messagesEndRef = useRef<HTMLDivElement | null>(null);

  const employeeMap = useMemo(() => {
    const map = new Map<string, DigitalEmployee>();
    for (const emp of employees) map.set(emp.id, emp);
    return map;
  }, [employees]);

  const activeGroup = useMemo(
    () => groups.find((g) => g.id === activeGroupId) ?? null,
    [groups, activeGroupId],
  );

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
    const list: MentionOption[] = enabled.map((e) => ({
      key: e.id,
      handle: e.handle,
      name: e.name,
      role: e.role || "数字员工",
      color: e.avatarColor,
    }));
    if (enabled.length > 1) {
      list.push({
        key: "__all__",
        handle: "全体",
        name: "全体成员",
        role: `依次串行调用 ${enabled.length} 位员工`,
        color: "violet",
      });
    }
    const q = mentionQuery.trim().toLowerCase();
    if (!q) return list;
    return list.filter(
      (item) =>
        item.handle.toLowerCase().includes(q) ||
        item.name.toLowerCase().includes(q) ||
        item.role.toLowerCase().includes(q),
    );
  }, [mentionQuery, activeMembers]);

  const loadBase = useCallback(async () => {
    try {
      const [groupList, empList] = await Promise.all([
        api.listChatGroups(),
        api.listEmployees(false),
      ]);
      setGroups(groupList);
      setEmployees(empList);
      setActiveGroupId((prev) => {
        if (prev && groupList.some((g) => g.id === prev)) return prev;
        return groupList[0]?.id ?? null;
      });
    } catch (error) {
      notify(`加载群聊数据失败：${errText(error)}`, "error");
    }
  }, [notify]);

  const loadMessages = useCallback(
    async (groupId: string, limit: number) => {
      try {
        const list = await api.listChatMessages(groupId, limit);
        setMessages(list);
      } catch (error) {
        notify(`加载群聊消息失败：${errText(error)}`, "error");
      } finally {
        setLoadingMoreMsgs(false);
      }
    },
    [notify],
  );

  useEffect(() => {
    void loadBase();
  }, [loadBase]);

  useEffect(() => {
    setMsgLimit(50);
  }, [activeGroupId]);

  useEffect(() => {
    if (!activeGroupId) {
      setMessages([]);
      return;
    }
    void loadMessages(activeGroupId, msgLimit);
  }, [activeGroupId, msgLimit, loadMessages]);

  useEffect(() => {
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages.length, activeGroupId]);

  useTauriEvent("chat-groups-changed", () => {
    void loadBase();
  });
  useTauriEvent("employees-changed", () => {
    void loadBase();
  });
  useTauriEvent<ChatMessage>("chat-message-created", (msg) => {
    if (msg.groupId !== activeGroupId) return;
    setMessages((prev) =>
      prev.some((item) => item.id === msg.id) ? prev : [...prev, msg],
    );
  });
  useTauriEvent<ChatMessage>("chat-message-updated", (msg) => {
    if (msg.groupId !== activeGroupId) return;
    setMessages((prev) => prev.map((item) => (item.id === msg.id ? msg : item)));
    if (msg.status !== "running" && msg.status !== "streaming") {
      setLiveLogs((prev) => {
        if (!(msg.id in prev)) return prev;
        const next = { ...prev };
        delete next[msg.id];
        return next;
      });
    }
  });
  useTauriEvent<ChunkEvent>("chat-message-chunk", (chunk) => {
    if (chunk.groupId !== activeGroupId) return;
    setLiveLogs((prev) => {
      const lines = prev[chunk.messageId] ?? [];
      const nextLines = [...lines.slice(-5), chunk.line];
      return { ...prev, [chunk.messageId]: nextLines };
    });
  });
  useTauriEvent<{ groupId: string }>("chat-messages-cleared", (payload) => {
    if (payload.groupId === activeGroupId) {
      setMessages([]);
      setLiveLogs({});
    }
  });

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
    if (!activeGroup || !knowledgeModal) return;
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
      );
      notify(`已沉淀至知识库：${doc.title}`, "success");
      setKnowledgeModal(null);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingKnowledge(false);
    }
  };

  const handleSaveToProjectMemory = async (msg: ChatMessage) => {
    if (!activeGroup) return;
    const emp = employeeMap.get(msg.senderId);
    const excerpt = msg.content.trim().slice(0, 600);
    if (!excerpt) return;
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
      message: `确定清空「${activeGroup.name}」的全部消息吗？`,
      danger: true,
    });
    if (!ok) return;
    try {
      await api.clearChatMessages(activeGroup.id);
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

  const handleSend = async () => {
    if (!activeGroup || sending) return;
    const text = draft.trim();
    if (!text) return;
    setSending(true);
    setMentionQuery(null);
    try {
      const res = await api.sendChatMessage(activeGroup.id, text);
      setDraft("");
      setMessages((prev) =>
        prev.some((m) => m.id === res.userMessage.id) ? prev : [...prev, res.userMessage],
      );
      if (res.triggeredEmployeeIds.length === 0) {
        notify("消息已发送（提示：输入 @员工名 可唤醒数字员工执行任务）", "info");
      }
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSending(false);
    }
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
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
    try {
      await api.abortChatMessage(messageId);
      notify("已中止该数字员工回复", "info");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const openMessageLog = async (msg: ChatMessage) => {
    if (!activeGroup) return;
    try {
      const log = await api.getChatMessageLog(activeGroup.id, msg.id);
      const emp = employeeMap.get(msg.senderId);
      setLogModal({
        title: `运行日志 · ${emp?.name ?? "数字员工"}`,
        content: log || "（暂无运行日志）",
      });
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const recentLinkedTasks = useMemo(() => {
    const ids: string[] = [];
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      for (const tid of messages[i].linkedTaskIds) {
        if (!ids.includes(tid)) ids.push(tid);
      }
    }
    return ids.slice(0, 8);
  }, [messages]);

  return (
    <div className="flex h-full overflow-hidden bg-slate-50">
      {/* 左侧群组列表 */}
      <aside className="flex w-64 shrink-0 flex-col border-r border-slate-200 bg-white">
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
                    <div className="flex shrink-0 items-center gap-0.5 opacity-0 transition group-hover:opacity-100">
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
                  {activeGroup.defaultWorkDir ? (
                    <span
                      className="hidden max-w-xs truncate rounded-md bg-slate-100 px-2 py-0.5 font-mono text-[11px] text-slate-500 sm:inline-block"
                      title={activeGroup.defaultWorkDir}
                    >
                      {activeGroup.defaultWorkDir}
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
                  onClick={() => openSaveKnowledgeModal()}
                  disabled={messages.length === 0}
                  className="px-2.5 py-1.5"
                  title="将当前群最近对话一键整理沉淀到知识库"
                >
                  <BookPlus size={12} /> 沉淀知识库
                </SecondaryButton>
                <SecondaryButton onClick={() => openEditGroup(activeGroup)} className="px-2.5 py-1.5">
                  <Pencil size={12} /> 群设置
                </SecondaryButton>
                <SecondaryButton onClick={() => void handleClearMessages()} className="px-2.5 py-1.5">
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

            {/* 消息列表 */}
            <div className="flex-1 space-y-4 overflow-y-auto px-6 py-5">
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
                    支持一次 @ 多位数字员工串行接力，例如让 @Jase 建单开发并导入指定目录纪要，再让 @晓诗 验证修改。
                  </p>
                </div>
              ) : (
                messages.map((msg) => {
                  const isUser = msg.senderType === "user";
                  const isSystem = msg.senderType === "system";
                  const emp = !isUser && !isSystem ? employeeMap.get(msg.senderId) : undefined;
                  const isRunning = msg.status === "running" || msg.status === "streaming";
                  const chunks = liveLogs[msg.id] ?? [];

                  if (isUser) {
                    return (
                      <div key={msg.id} className="flex justify-end">
                        <div className="max-w-[78%] rounded-2xl rounded-tr-sm bg-indigo-600 px-4 py-3 text-xs leading-6 text-white shadow-sm">
                          <div className="whitespace-pre-wrap break-words">{msg.content}</div>
                          <div className="mt-1.5 text-right text-[10px] text-indigo-200">
                            {msg.createdAt}
                          </div>
                        </div>
                      </div>
                    );
                  }

                  if (isSystem) {
                    return (
                      <div key={msg.id} className="flex justify-center">
                        <div className="max-w-[80%] rounded-full border border-slate-200 bg-white/90 px-3.5 py-1.5 text-center text-[11px] text-slate-500 shadow-sm">
                          {msg.content}
                        </div>
                      </div>
                    );
                  }

                  return (
                    <div key={msg.id} className="flex items-start gap-3">
                      <div
                        className={cn(
                          "mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-xs font-semibold text-white shadow-sm",
                          empBg(emp?.avatarColor),
                        )}
                      >
                        {(emp?.name ?? "AI").slice(0, 1).toUpperCase()}
                      </div>
                      <div className="min-w-0 max-w-[82%] flex-1">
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

                        <div className="overflow-hidden rounded-2xl rounded-tl-sm border border-slate-200 bg-white px-4 py-3 shadow-card">
                          {isRunning ? (
                            <div className="space-y-2">
                              <div className="flex items-center justify-between gap-2">
                                <span className="min-w-0 truncate text-xs text-slate-600">
                                  {chunks.length > 0
                                    ? chunks[chunks.length - 1]
                                    : "正在处理你的请求…"}
                                </span>
                                <button
                                  type="button"
                                  onClick={() => void handleAbort(msg.id)}
                                  className="inline-flex shrink-0 items-center gap-1 rounded-lg bg-rose-50 px-2 py-1 text-[11px] font-medium text-rose-600 hover:bg-rose-100"
                                >
                                  <Square size={10} /> 中止
                                </button>
                              </div>
                              {chunks.length > 1 ? (
                                <div className="space-y-0.5 rounded-lg border border-slate-100 bg-slate-50 px-2.5 py-2 text-[11px] leading-5 text-slate-500">
                                  {chunks.slice(-4).map((line, idx) => (
                                    <div key={idx} className="truncate">
                                      {line}
                                    </div>
                                  ))}
                                </div>
                              ) : null}
                            </div>
                          ) : (
                            <MarkdownView
                              content={msg.content || "（无正文）"}
                              className="text-xs leading-6 text-slate-700"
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
                                  onClick={() => onNavigateToTasks?.()}
                                  className="inline-flex items-center gap-1 rounded-md border border-indigo-200 bg-indigo-50/70 px-2 py-0.5 font-mono text-[11px] text-indigo-700 transition hover:bg-indigo-100"
                                  title="前往任务工作台查看"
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
                                  {activeGroup.defaultWorkDir ? (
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

            {/* 底部输入区 */}
            <div className="relative border-t border-slate-200 bg-white px-5 py-3">
              {/* @ 联想浮层 */}
              {mentionQuery !== null && mentionOptions.length > 0 ? (
                <div className="absolute bottom-full left-5 z-20 mb-2 w-72 overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xl">
                  <div className="border-b border-slate-100 px-3 py-1.5 text-[10px] font-medium text-slate-400">
                    选择要 @ 的数字员工（↑↓ 选择，Enter 确认）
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
                          <p className="truncate text-[10px] text-slate-400">{opt.role}</p>
                        </div>
                      </button>
                    ))}
                  </div>
                </div>
              ) : null}

              {/* 快捷 @ 与目录插入栏 */}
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
                <button
                  type="button"
                  onClick={() => void insertLocalDirIntoDraft()}
                  className="ml-auto inline-flex items-center gap-1 rounded-lg px-2 py-0.5 text-[11px] text-slate-500 transition hover:bg-slate-100 hover:text-indigo-600"
                  title="选择本地目录路径插入消息"
                >
                  <FolderOpen size={12} /> 插入本地目录
                </button>
              </div>

              <div className="flex items-end gap-2">
                <textarea
                  ref={inputRef}
                  value={draft}
                  onChange={(e) => handleDraftChange(e.target.value, e.target.selectionStart)}
                  onKeyDown={handleKeyDown}
                  rows={2}
                  placeholder="输入指令，使用 @Jase、@晓诗 触发数字员工（Enter 发送，Shift+Enter 换行）…"
                  className="max-h-36 flex-1 resize-y rounded-xl border border-slate-200 bg-slate-50 px-3.5 py-2.5 text-xs leading-5 text-slate-800 outline-none transition placeholder:text-slate-400 focus:border-indigo-400 focus:bg-white focus:ring-2 focus:ring-indigo-100"
                />
                <PrimaryButton
                  onClick={() => void handleSend()}
                  disabled={sending || !draft.trim()}
                  className="h-10 px-4"
                >
                  {sending ? <Loader2 size={14} className="animate-spin" /> : <Send size={14} />}
                  发送
                </PrimaryButton>
              </div>
            </div>
          </>
        )}
      </section>

      {/* 右侧群信息面板 */}
      {activeGroup && showInspector ? (
        <aside className="hidden w-64 shrink-0 flex-col border-l border-slate-200 bg-white xl:flex">
          <div className="border-b border-slate-100 px-4 py-3.5">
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
                      <p className="truncate text-[10px] text-slate-400">{emp.role}</p>
                    </div>
                  </button>
                ))}
              </div>
            </div>

            <div>
              <p className="mb-1.5 text-[11px] font-medium text-slate-500">默认项目目录</p>
              <p className="break-all rounded-lg bg-slate-50 p-2.5 font-mono text-[11px] text-slate-600">
                {activeGroup.defaultWorkDir || "未绑定（可在「群设置」中指定）"}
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
                      onClick={() => onNavigateToTasks?.()}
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
            <p className="mb-2 text-xs font-medium text-slate-600">选择群成员（数字员工）</p>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {employees.map((emp) => {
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
                      <p className="truncate text-[10px] text-slate-400">{emp.role}</p>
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
          <div className="space-y-4">
            <Field label="知识库文档标题">
              <input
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
          </div>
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
    </div>
  );
}
