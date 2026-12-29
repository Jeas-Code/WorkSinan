import { useSavedDraft } from "../lib/useSavedDraft";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { writeText as writeClipboardText } from "@tauri-apps/plugin-clipboard-manager";
import {
  AppWindow,
  BookOpen,
  Bot,
  Calendar,
  Check,
  Cloud,
  Copy,
  Database,
  ExternalLink,
  FileText,
  FolderOpen,
  ImagePlus,
  ListPlus,
  Loader2,
  MessageSquare,
  Pencil,
  Plus,
  Search,
  Send,
  Sparkles,
  Square,
  Terminal,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import { api } from "../lib/api";
import { useConfirm } from "../lib/confirm";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  AttachmentInput,
  Bootstrap,
  ChatToolCallLog,
  DigitalEmployee,
  QuickChatMessage,
  QuickChatSession,
  ToastTone,
  ToolInfo,
} from "../lib/types";
import { cn, errText } from "../lib/utils";
import { MarkdownView } from "../components/Markdown";
import { PrimaryButton } from "../components/ui";

type EngineGroup = "tools" | "employees";

interface StagedAttachment {
  id: string;
  name: string;
  kind: "image" | "file";
  previewUrl?: string;
  input: AttachmentInput;
}

interface UiPrivateMessage {
  id: string;
  requestId?: string;
  role: "user" | "assistant";
  content: string;
  statusText?: string;
  engineLabel?: string;
  status: "streaming" | "done" | "error" | "aborted";
  attachments: Array<{ name: string; kind: "image" | "file"; previewUrl?: string }>;
  toolCallsLog: ChatToolCallLog[];
  linkedTaskIds: string[];
  promptForSave?: string;
  createdAt: string;
}

interface QuickChatStreamEvent {
  requestId: string;
  sessionId?: string | null;
  messageId?: string | null;
  kind: "status" | "chunk" | "done" | "error" | "aborted" | string;
  content: string;
  engineLabel?: string | null;
  toolCallsLog?: ChatToolCallLog[] | null;
  linkedTaskIds?: string[] | null;
}

function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(new Error("读取粘贴文件失败"));
    reader.readAsDataURL(file);
  });
}

function dateKeyOf(ts: string): string {
  return (ts || "").slice(0, 10) || "未知日期";
}

function formatDateHeading(dateStr: string): string {
  const now = new Date();
  const today = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
  const y = new Date(now.getTime() - 86400_000);
  const yesterday = `${y.getFullYear()}-${String(y.getMonth() + 1).padStart(2, "0")}-${String(y.getDate()).padStart(2, "0")}`;
  if (dateStr === today) return "今天";
  if (dateStr === yesterday) return "昨天";
  return dateStr;
}

function extractTitle(content: string): string {
  const firstLine =
    content
      .split(/\r?\n/)
      .map((l) => l.trim())
      .find((l) => l.length > 0) ?? "私聊沉淀";
  const cleaned = firstLine.replace(/^#+\s*/, "").trim();
  if (cleaned.length <= 42) return cleaned || "私聊沉淀";
  return `${cleaned.slice(0, 42)}…`;
}

function mapDbMessages(list: QuickChatMessage[]): UiPrivateMessage[] {
  let lastUserPrompt = "";
  return list.map((m) => {
    if (m.role === "user") lastUserPrompt = m.content;
    return {
      id: m.id,
      role: m.role === "user" ? "user" : "assistant",
      content: m.content,
      engineLabel: m.engineLabel ?? undefined,
      status:
        m.status === "streaming" ||
        m.status === "done" ||
        m.status === "error" ||
        m.status === "aborted"
          ? m.status
          : "done",
      attachments: (m.attachments ?? []).map((a) => ({
        name: a.name,
        kind: a.kind === "image" ? "image" : "file",
      })),
      toolCallsLog: m.toolCallsLog ?? [],
      linkedTaskIds: m.linkedTaskIds ?? [],
      promptForSave: m.role === "assistant" ? lastUserPrompt : undefined,
      createdAt: m.createdAt,
    };
  });
}

function toolModeIcon(tool: ToolInfo) {
  const mode = tool.mode.toLowerCase();
  if (mode === "cloud" || tool.key === "cloud_llm") return Cloud;
  if (mode === "gui" || mode === "desktop") return AppWindow;
  return Terminal;
}

export default function PrivateChatsView({
  notify,
  onNavigateToTasks,
  initialSessionId,
  onConsumeInitialSessionId,
  modeSwitcher,
}: {
  notify: (message: string, tone?: ToastTone) => void;
  onNavigateToTasks?: (taskId?: string) => void;
  initialSessionId?: string | null;
  onConsumeInitialSessionId?: () => void;
  modeSwitcher?: ReactNode;
}) {
  const confirm = useConfirm();
  const [bootstrap, setBootstrap] = useState<Bootstrap | null>(null);
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);

  const [sessions, setSessions] = useState<QuickChatSession[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(null);
  const [messages, setMessages] = useState<UiPrivateMessage[]>([]);
  const [activeRequestId, setActiveRequestId] = useState<string | null>(null);

  // 左侧筛选：关键词、AI 工具/数字员工、创建日期
  const [keyword, setKeyword] = useState("");
  const [targetFilter, setTargetFilter] = useState("all");
  const [dateFilter, setDateFilter] = useState("");

  // 重命名状态
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");

  // 底部发消息状态
  const [engineGroup, setEngineGroup] = useState<EngineGroup>("tools");
  const [selectedTool, setSelectedTool] = useState("cloud_llm");
  const [selectedEmployeeId, setSelectedEmployeeId] = useState("");
  const [enableWorkspaceMcp, setEnableWorkspaceMcp] = useState(true);
  const [workDir, setWorkDir] = useState("");
  const [draft, setDraft] = useState("");
  const [attachments, setAttachments] = useState<StagedAttachment[]>([]);
  const [dragging, setDragging] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const messagesEndRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const activeSessionIdRef = useRef<string | null>(activeSessionId);
  activeSessionIdRef.current = activeSessionId;
  const historyRequest = useRef(0);
  const composerKey = useRef("");
  composerKey.current = JSON.stringify([bootstrap?.workspaceRoot, activeSessionId]);
  const saved = useSavedDraft({
    kind: "private", scope: activeSessionId ?? "new",
    title: sessions.find(s => s.id === activeSessionId)?.title ?? "新私聊",
    value: { draft, attachments }, empty: !draft.trim() && !attachments.length,
    reset: () => { setDraft(""); setAttachments([]); },
    restore: data => { setDraft(data.draft); setAttachments(data.attachments); },
  });
  const skipNextLoadSessionIdRef = useRef<string | null>(null);
  const lastSyncedSessionIdRef = useRef<string | null>(null);

  const loadBase = useCallback(async () => {
    try {
      const [bs, emps] = await Promise.all([
        api.getBootstrap(),
        api.listEmployees(true).catch(() => []),
      ]);
      setBootstrap(bs);
      setEmployees(emps);
      setSelectedTool((prev) => {
        if (prev && (prev === "cloud_llm" || bs.tools.some((t) => t.key === prev))) {
          return prev;
        }
        return bs.quickCapture.defaultTool || bs.tools[0]?.key || "cloud_llm";
      });
      setSelectedEmployeeId((prev) => {
        if (prev && emps.some((e) => e.id === prev)) return prev;
        return emps[0]?.id ?? "";
      });
    } catch (error) {
      notify(`加载基础配置失败：${errText(error)}`, "error");
    }
  }, [notify]);

  const loadSessions = useCallback(async () => {
    try {
      let toolKey: string | null = null;
      let employeeId: string | null = null;
      if (targetFilter.startsWith("tool:")) {
        toolKey = targetFilter.slice(5);
      } else if (targetFilter.startsWith("emp:")) {
        employeeId = targetFilter.slice(4);
      }
      const list = await api.listQuickChatSessions({
        toolKey,
        employeeId,
        datePrefix: dateFilter.trim() || null,
        keyword: keyword.trim() || null,
        limit: 200,
      });
      setSessions(list);
    } catch (error) {
      notify(`加载 AI 私聊记录失败：${errText(error)}`, "error");
    }
  }, [dateFilter, keyword, notify, targetFilter]);

  const loadMessages = useCallback(
    async (sessionId: string) => {
      try {
        const request = ++historyRequest.current;
        const rows = await api.getQuickChatMessages(sessionId, 200);
        if (activeSessionIdRef.current !== sessionId) return;
        if (request !== historyRequest.current) return;
        setMessages(mapDbMessages(rows));
      } catch (error) {
        notify(`加载会话消息失败：${errText(error)}`, "error");
      }
    },
    [notify],
  );

  useEffect(() => {
    void loadBase();
  }, [loadBase]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void loadSessions();
    }, 120);
    return () => window.clearTimeout(timer);
  }, [loadSessions]);

  // 响应从悬浮助手跳转打开指定会话
  useEffect(() => {
    if (!initialSessionId) return;
    setActiveSessionId(initialSessionId);
    onConsumeInitialSessionId?.();
  }, [initialSessionId, onConsumeInitialSessionId]);

  // 仅在切换会话时加载历史消息，避免流式输出期间因 sessions 刷新覆盖实时进度
  useEffect(() => {
    if (!activeSessionId) {
      historyRequest.current += 1;
      setActiveRequestId(null);
      lastSyncedSessionIdRef.current = null;
      setMessages([]);
      return;
    }
    if (skipNextLoadSessionIdRef.current === activeSessionId) {
      skipNextLoadSessionIdRef.current = null;
      return;
    }
    setMessages([]);
    setActiveRequestId(null);
    void loadMessages(activeSessionId);
  }, [activeSessionId, loadMessages]);

  // 首次选中某个会话时同步其 MCP、工作目录与引擎配置
  useEffect(() => {
    if (!activeSessionId || lastSyncedSessionIdRef.current === activeSessionId) return;
    const sess = sessions.find((s) => s.id === activeSessionId);
    if (!sess) return;
    lastSyncedSessionIdRef.current = activeSessionId;
    setEnableWorkspaceMcp(sess.enableWorkspaceMcp);
    setWorkDir(sess.workDir ?? "");
    if (sess.targetType === "employee" && sess.employeeId) {
      setEngineGroup("employees");
      setSelectedEmployeeId(sess.employeeId);
    } else if (sess.toolKey) {
      setEngineGroup("tools");
      setSelectedTool(sess.toolKey);
    }
  }, [activeSessionId, sessions]);

  useTauriEvent("quick-chat-sessions-changed", () => {
    void loadSessions();
  });

  useTauriEvent<QuickChatStreamEvent>("quick-chat-event", (ev) => {
    if (ev.sessionId && activeSessionIdRef.current && ev.sessionId !== activeSessionIdRef.current) {
      return;
    }
    setMessages((prev) =>
      prev.map((m) => {
        const matched =
          m.requestId === ev.requestId ||
          m.id === ev.requestId ||
          (ev.messageId && m.id === ev.messageId);
        if (!matched) return m;
        if (ev.kind === "status") {
          if (m.status !== "streaming") return m;
          return {
            ...m,
            statusText: ev.content,
            engineLabel: ev.engineLabel ?? m.engineLabel,
          };
        }
        if (ev.kind === "chunk") {
          if (m.status !== "streaming") return m;
          return {
            ...m,
            content: ev.content,
            engineLabel: ev.engineLabel ?? m.engineLabel,
          };
        }
        if (ev.kind === "done") {
          return {
            ...m,
            content: ev.content,
            statusText: undefined,
            engineLabel: ev.engineLabel ?? m.engineLabel,
            toolCallsLog: ev.toolCallsLog ?? m.toolCallsLog,
            linkedTaskIds: ev.linkedTaskIds ?? m.linkedTaskIds,
            status: "done",
          };
        }
        if (ev.kind === "aborted") {
          return {
            ...m,
            content: m.content ? `${m.content}\n\n> 已停止生成` : ev.content,
            statusText: undefined,
            toolCallsLog: ev.toolCallsLog ?? m.toolCallsLog,
            linkedTaskIds: ev.linkedTaskIds ?? m.linkedTaskIds,
            status: "aborted",
          };
        }
        return {
          ...m,
          content: ev.content,
          statusText: undefined,
          engineLabel: ev.engineLabel ?? m.engineLabel,
          toolCallsLog: ev.toolCallsLog ?? m.toolCallsLog,
          linkedTaskIds: ev.linkedTaskIds ?? m.linkedTaskIds,
          status: "error",
        };
      }),
    );
    if (ev.kind !== "chunk" && ev.kind !== "status") {
      setActiveRequestId((curr) => (curr === ev.requestId ? null : curr));
    }
  });

  useEffect(() => {
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages]);

  const tools = useMemo(() => bootstrap?.tools ?? [], [bootstrap]);
  const hasCloudTool = useMemo(
    () => tools.some((t) => t.key === "cloud_llm" || t.mode.toLowerCase() === "cloud"),
    [tools],
  );
  const activeTool = useMemo(
    () => tools.find((t) => t.key === selectedTool) ?? null,
    [tools, selectedTool],
  );
  const activeEmployee = useMemo(
    () => employees.find((e) => e.id === selectedEmployeeId) ?? employees[0] ?? null,
    [employees, selectedEmployeeId],
  );

  const currentEngineLabel =
    engineGroup === "employees"
      ? activeEmployee
        ? `@${activeEmployee.name}`
        : "数字员工"
      : selectedTool === "cloud_llm"
        ? "云端大模型"
        : activeTool?.name ?? "AI";

  const activeSession = useMemo(
    () => sessions.find((s) => s.id === activeSessionId) ?? null,
    [sessions, activeSessionId],
  );

  const groupedSessions = useMemo(() => {
    const map = new Map<string, QuickChatSession[]>();
    for (const s of sessions) {
      const dk = dateKeyOf(s.createdAt);
      const arr = map.get(dk);
      if (arr) arr.push(s);
      else map.set(dk, [s]);
    }
    return Array.from(map.entries());
  }, [sessions]);

  const handleNewChat = () => {
    if (activeRequestId) {
      void api.quickChatAbort(activeRequestId).catch(() => false);
      setActiveRequestId(null);
    }
    setActiveSessionId(null);
    setMessages([]);
    window.setTimeout(() => inputRef.current?.focus(), 40);
  };

  const handleDeleteSession = async (sess: QuickChatSession) => {
    const ok = await confirm({
      title: "删除私聊记录",
      message: `确定删除会话「${sess.title}」及其全部聊天记录吗？此操作不可恢复。`,
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteQuickChatSession(sess.id);
      if (activeSessionIdRef.current === sess.id) {
        setActiveSessionId(null);
        setMessages([]);
      }
      notify("已删除私聊记录", "success");
      void loadSessions();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleCommitRename = async (sessionId: string) => {
    const trimmed = renameDraft.trim();
    setRenamingId(null);
    if (!trimmed) return;
    try {
      await api.updateQuickChatSession(sessionId, { title: trimmed });
      void loadSessions();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleToggleMcp = async () => {
    const next = !enableWorkspaceMcp;
    setEnableWorkspaceMcp(next);
    if (activeSessionId) {
      await api
        .updateQuickChatSession(activeSessionId, { enableWorkspaceMcp: next })
        .catch(() => undefined);
    }
  };

  const addFilesFromBrowser = useCallback(
    async (files: FileList | File[]) => {
      const at = composerKey.current;
      const list = Array.from(files);
      if (list.length === 0) return;
      const added: StagedAttachment[] = [];
      for (const file of list) {
        if (file.size > 15 * 1024 * 1024) {
          notify(`文件「${file.name}」超过 15 MB 上限，已跳过`, "error");
          continue;
        }
        try {
          const dataUrl = await fileToBase64(file);
          const isImage = file.type.startsWith("image/");
          const fallbackName = isImage
            ? `截图_${new Date().toISOString().replace(/[:.]/g, "-").slice(11, 19)}.png`
            : file.name || "附件";
          added.push({
            id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
            name: file.name || fallbackName,
            kind: isImage ? "image" : "file",
            previewUrl: isImage ? dataUrl : undefined,
            input: { name: file.name || fallbackName, dataBase64: dataUrl },
          });
        } catch (err) {
          notify(errText(err), "error");
        }
      }
      if (at !== composerKey.current) return;
      if (added.length > 0) setAttachments((prev) => [...prev, ...added]);
    },
    [notify],
  );

  const handlePaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(e.clipboardData?.files ?? []);
    if (files.length === 0) return;
    e.preventDefault();
    void addFilesFromBrowser(files);
  };

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    setDragging(false);
    if (e.dataTransfer?.files?.length) {
      void addFilesFromBrowser(e.dataTransfer.files);
    }
  };

  const pickFiles = async () => {
    try {
      const targetComposer = composerKey.current;
      const picked = await openDialog({ multiple: true, title: "选择图片或文件附件" });
      if (!picked || targetComposer !== composerKey.current) return;
      const paths = Array.isArray(picked) ? picked : [picked];
      setAttachments((prev) => [
        ...prev,
        ...paths.map((p) => {
          const name = p.split(/[\\/]/).pop() || p;
          const isImage = /\.(png|jpe?g|webp|gif|bmp)$/i.test(name);
          return {
            id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
            name,
            kind: isImage ? ("image" as const) : ("file" as const),
            input: { name, path: p },
          };
        }),
      ]);
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const pickWorkDir = async () => {
    try {
      const targetComposer = composerKey.current;
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择绑定项目目录（可选）",
      });
      if (targetComposer === composerKey.current && typeof picked === "string") {
        setWorkDir(picked);
        if (activeSessionId) {
          await api
            .updateQuickChatSession(activeSessionId, { workDir: picked })
            .catch(() => undefined);
        }
      }
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleSend = async () => {
    if (activeRequestId) return;
    const trimmed = draft.trim();
    if (!trimmed && attachments.length === 0) return;

    const requestId = `pc-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    const userPrompt =
      trimmed || `请结合附带的 ${attachments.length} 个文件直接解答与分析。`;

    const history = messages
      .filter((m) => m.status === "done" && m.content.trim().length > 0)
      .slice(-12)
      .map((m) => ({ role: m.role, content: m.content }));

    const nowLabel = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    const userMsg: UiPrivateMessage = {
      id: `${requestId}-u`,
      role: "user",
      content: userPrompt,
      status: "done",
      attachments: attachments.map((a) => ({
        name: a.name,
        kind: a.kind,
        previewUrl: a.previewUrl,
      })),
      toolCallsLog: [],
      linkedTaskIds: [],
      createdAt: nowLabel,
    };
    const assistantMsg: UiPrivateMessage = {
      id: requestId,
      requestId,
      role: "assistant",
      content: "",
      engineLabel: currentEngineLabel,
      status: "streaming",
      attachments: [],
      toolCallsLog: [],
      linkedTaskIds: [],
      promptForSave: userPrompt,
      createdAt: nowLabel,
    };

    const at = composerKey.current;
    const finish = saved.submission();
    const stagedInputs = attachments.map((a) => a.input);
    setMessages((prev) => [...prev, userMsg, assistantMsg]);
    historyRequest.current += 1;
    setActiveRequestId(requestId);

    try {
      const launched = await api.quickChatAsk({
        requestId,
        prompt: userPrompt,
        toolKey: engineGroup === "tools" ? selectedTool || "cloud_llm" : null,
        employeeId: engineGroup === "employees" ? activeEmployee?.id ?? null : null,
        sessionId: activeSessionId,
        enableWorkspaceMcp,
        history,
        attachments: stagedInputs,
        workDir: workDir.trim() || null,
      });
      const unchanged = finish();
      if (at !== composerKey.current) return;
      if (unchanged) {
        setDraft("");
        setAttachments([]);
      }
      skipNextLoadSessionIdRef.current = launched.sessionId;
      lastSyncedSessionIdRef.current = launched.sessionId;
      setActiveSessionId(launched.sessionId);
      setMessages((prev) =>
        prev.map((m) => {
          if (m.id === `${requestId}-u`) return { ...m, id: launched.userMessageId };
          if (m.id === requestId)
            return {
              ...m,
              id: launched.assistantMessageId,
              requestId,
              engineLabel: launched.engineLabel,
            };
          return m;
        }),
      );
    } catch (error) {
      if (composerKey.current !== at) return;
      setActiveRequestId(curr => curr === requestId ? null : curr);
      setMessages((prev) =>
        prev.map((m) =>
          m.requestId === requestId || m.id === requestId
            ? { ...m, content: errText(error), status: "error" }
            : m,
        ),
      );
    }
  };

  const handleAbort = async () => {
    if (!activeRequestId) return;
    await api.quickChatAbort(activeRequestId).catch(() => false);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void handleSend();
    }
  };

  const handleCopy = (msg: UiPrivateMessage) => {
    writeClipboardText(msg.content)
      .then(() => {
        setCopiedId(msg.id);
        window.setTimeout(() => setCopiedId((c) => (c === msg.id ? null : c)), 1500);
      })
      .catch(() => notify("复制失败", "error"));
  };

  const handleConvertToTask = async (msg: UiPrivateMessage) => {
    try {
      const title = extractTitle(msg.promptForSave || msg.content);
      const created = await api.createTask({
        title,
        description: `【原提问】\n${msg.promptForSave ?? ""}\n\n【${msg.engineLabel ?? "AI"} 回复】\n${msg.content}`,
        assignedTool: activeTool?.key ?? null,
        autoRun: false,
        priority: 1,
        workDir: workDir.trim() || null,
        tags: ["私聊转存"],
      });
      notify(`已转存为待办「${created.title}」`, "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleSaveToKnowledge = async (msg: UiPrivateMessage) => {
    try {
      const title = extractTitle(msg.promptForSave || msg.content);
      const doc = await api.createDocument("knowledge", title, ["AI私聊沉淀"]);
      const body = `# ${title}\n\n## 提问\n${msg.promptForSave ?? ""}\n\n## ${msg.engineLabel ?? "AI"} 回答\n${msg.content}\n`;
      await api.saveDocument(doc.relPath, body);
      notify(`已保存到知识库《${title}》`, "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  return (
    <div className="flex h-full overflow-hidden bg-slate-50">
      {/* 左侧私聊会话列表 */}
      <aside className="flex w-72 shrink-0 flex-col border-r border-slate-200 bg-white">
        {modeSwitcher}
        <div className="flex items-center justify-between border-b border-slate-100 px-4 py-3">
          <div>
            <h1 className="text-sm font-semibold text-slate-900">AI 私聊记录</h1>
            <p className="text-[11px] text-slate-400">悬浮助手与 1v1 历史会话</p>
          </div>
          <button
            type="button"
            onClick={handleNewChat}
            title="新建 AI 私聊"
            className="rounded-lg bg-indigo-600 p-1.5 text-white shadow-sm transition hover:bg-indigo-500"
          >
            <Plus size={15} />
          </button>
        </div>

        {/* 筛选栏：关键词 + AI工具/员工 + 创建日期 */}
        <div className="space-y-2 border-b border-slate-100 p-2.5">
          <div className="relative">
            <Search
              size={12}
              className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-400"
            />
            <input
              value={keyword}
              onChange={(e) => setKeyword(e.target.value)}
              placeholder="搜索标题、聊天内容…"
              className="w-full rounded-lg border border-slate-200 bg-slate-50 py-1.5 pl-7 pr-2 text-xs text-slate-700 outline-none focus:border-indigo-400 focus:bg-white"
            />
          </div>
          <div className="grid grid-cols-2 gap-1.5">
            <select
              value={targetFilter}
              onChange={(e) => setTargetFilter(e.target.value)}
              className="w-full rounded-lg border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] text-slate-600 outline-none focus:border-indigo-400 focus:bg-white"
              title="按 AI 工具或数字员工筛选"
            >
              <option value="all">全部对象</option>
              <option value="tool:cloud_llm">云端大模型</option>
              {tools
                .filter((t) => t.key !== "cloud_llm")
                .map((t) => (
                  <option key={t.key} value={`tool:${t.key}`}>
                    {t.name}
                  </option>
                ))}
              {employees.map((emp) => (
                <option key={emp.id} value={`emp:${emp.id}`}>
                  @{emp.name}
                </option>
              ))}
            </select>
            <div className="relative flex items-center">
              <input
                type="date"
                value={dateFilter}
                onChange={(e) => setDateFilter(e.target.value)}
                className="w-full rounded-lg border border-slate-200 bg-slate-50 px-1.5 py-1 text-[11px] text-slate-600 outline-none focus:border-indigo-400 focus:bg-white"
                title="按创建日期筛选"
              />
              {dateFilter ? (
                <button
                  type="button"
                  onClick={() => setDateFilter("")}
                  className="ml-0.5 rounded p-0.5 text-slate-400 hover:text-slate-700"
                  title="清除日期筛选"
                >
                  <X size={11} />
                </button>
              ) : null}
            </div>
          </div>
        </div>

        {/* 按创建日期分组的会话列表 */}
        <div className="flex-1 space-y-3 overflow-y-auto p-2.5">
          {groupedSessions.length === 0 ? (
            <p className="px-3 py-10 text-center text-xs text-slate-400">
              暂无符合条件的私聊记录
            </p>
          ) : (
            groupedSessions.map(([dateStr, items]) => (
              <div key={dateStr} className="space-y-1">
                <div className="flex items-center gap-1 px-1.5 text-[10.5px] font-medium text-slate-400">
                  <Calendar size={10} />
                  <span>{formatDateHeading(dateStr)}</span>
                  <span className="ml-auto text-[10px]">{items.length}</span>
                </div>
                {items.map((sess) => {
                  const active = sess.id === activeSessionId;
                  return (
                    <div
                      key={sess.id}
                      onClick={() => setActiveSessionId(sess.id)}
                      className={cn(
                        "group cursor-pointer rounded-xl border px-3 py-2.5 transition",
                        active
                          ? "border-indigo-200 bg-indigo-50/75"
                          : "border-transparent hover:bg-slate-50",
                      )}
                    >
                      <div className="flex items-center justify-between gap-1.5">
                        {renamingId === sess.id ? (
                          <input
                            autoFocus
                            value={renameDraft}
                            onClick={(e) => e.stopPropagation()}
                            onChange={(e) => setRenameDraft(e.target.value)}
                            onBlur={() => void handleCommitRename(sess.id)}
                            onKeyDown={(e) => {
                              if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
                              if (e.key === "Enter") void handleCommitRename(sess.id);
                              if (e.key === "Escape") setRenamingId(null);
                            }}
                            className="w-full rounded border border-indigo-400 bg-white px-1.5 py-0.5 text-xs text-slate-800 outline-none"
                          />
                        ) : (
                          <span
                            className={cn(
                              "truncate text-xs font-semibold",
                              active ? "text-indigo-900" : "text-slate-800",
                            )}
                          >
                            {sess.title}
                          </span>
                        )}
                        <div className="hidden shrink-0 items-center gap-0.5 group-hover:flex">
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              setRenamingId(sess.id);
                              setRenameDraft(sess.title);
                            }}
                            className="rounded p-1 text-slate-400 hover:bg-white hover:text-indigo-600"
                            title="重命名会话"
                          >
                            <Pencil size={11} />
                          </button>
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              void handleDeleteSession(sess);
                            }}
                            className="rounded p-1 text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                            title="删除会话"
                          >
                            <Trash2 size={11} />
                          </button>
                        </div>
                      </div>
                      {sess.lastPreview ? (
                        <p className="mt-1 line-clamp-1 text-[11px] text-slate-400">
                          {sess.lastPreview}
                        </p>
                      ) : null}
                      <div className="mt-1.5 flex items-center justify-between text-[10px] text-slate-400">
                        <span className="truncate rounded bg-slate-100 px-1.5 py-0.5 font-medium text-slate-600">
                          {sess.engineLabel}
                        </span>
                        <span>
                          {sess.messageCount} 条 · {sess.createdAt.slice(11, 16)}
                        </span>
                      </div>
                    </div>
                  );
                })}
              </div>
            ))
          )}
        </div>
      </aside>

      {/* 右侧对话区 */}
      <section
        className="relative flex min-w-0 flex-1 flex-col"
        onDragOver={(e) => {
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={handleDrop}
      >
        {dragging ? (
          <div className="pointer-events-none absolute inset-3 z-30 flex items-center justify-center rounded-2xl border-2 border-dashed border-indigo-400 bg-indigo-50/90 text-xs font-medium text-indigo-700">
            松开鼠标即可添加图片或文件附件
          </div>
        ) : null}

        <header className="flex items-center justify-between gap-3 border-b border-slate-200 bg-white px-5 py-3">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <h2 className="truncate text-sm font-semibold text-slate-900">
                {activeSession ? activeSession.title : `新私聊 · ${currentEngineLabel}`}
              </h2>
              <span className="shrink-0 rounded-md bg-indigo-50 px-2 py-0.5 text-[11px] font-medium text-indigo-700">
                {activeSession ? activeSession.engineLabel : currentEngineLabel}
              </span>
              {activeSession ? (
                <span className="hidden text-[11px] text-slate-400 sm:inline">
                  创建于 {activeSession.createdAt.slice(0, 16)}
                </span>
              ) : null}
            </div>
            {workDir ? (
              <p className="mt-0.5 truncate font-mono text-[11px] text-slate-400" title={workDir}>
                项目目录：{workDir}
              </p>
            ) : null}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              onClick={() => void handleToggleMcp()}
              className={cn(
                "inline-flex items-center gap-1 rounded-lg border px-2.5 py-1.5 text-[11.5px] font-medium transition",
                enableWorkspaceMcp
                  ? "border-emerald-300 bg-emerald-50 text-emerald-700"
                  : "border-slate-200 bg-white text-slate-500 hover:bg-slate-50",
              )}
              title="按需接入 WorkSinan 知识库、会议纪要与项目 MCP 工具"
            >
              <Database size={12} />
              知识库 &amp; MCP：{enableWorkspaceMcp ? "已开启" : "已关闭"}
            </button>
            {activeSession ? (
              <button
                type="button"
                onClick={() => void handleDeleteSession(activeSession)}
                className="rounded-lg border border-slate-200 bg-white p-1.5 text-slate-400 transition hover:border-rose-200 hover:bg-rose-50 hover:text-rose-600"
                title="删除当前会话"
              >
                <Trash2 size={14} />
              </button>
            ) : null}
          </div>
        </header>

        {/* 消息内容区 */}
        <div className="flex-1 space-y-4 overflow-y-auto px-5 py-5">
          {messages.length === 0 ? (
            <div className="mx-auto mt-10 max-w-md rounded-2xl border border-dashed border-slate-200 bg-white/80 p-6 text-center">
              <MessageSquare size={24} className="mx-auto mb-2 text-indigo-500" />
              <p className="text-xs font-semibold text-slate-800">
                与 AI 工具或数字员工 1v1 持久化私聊
              </p>
              <p className="mt-1.5 text-[11px] leading-5 text-slate-500">
                所有悬浮助手对话都会同步保存在这里，支持按 AI 工具、关键词与创建日期筛选，随时回来继续追问；开启「知识库 &amp; MCP」即可直接查询会议纪要、知识库或派发任务修改项目配置。
              </p>
            </div>
          ) : (
            messages.map((msg) =>
              msg.role === "user" ? (
                <div key={msg.id} className="flex justify-end">
                  <div className="max-w-[78%] rounded-2xl rounded-tr-sm bg-indigo-600 px-4 py-3 text-xs leading-6 text-white shadow-sm">
                    {msg.attachments.length > 0 ? (
                      <div className="mb-2 flex flex-wrap gap-1.5">
                        {msg.attachments.map((att, idx) =>
                          att.kind === "image" && att.previewUrl ? (
                            <img
                              key={idx}
                              src={att.previewUrl}
                              alt={att.name}
                              className="h-16 w-20 rounded-lg border border-white/25 object-cover"
                            />
                          ) : (
                            <span
                              key={idx}
                              className="inline-flex items-center gap-1 rounded-md bg-white/15 px-2 py-0.5 text-[11px]"
                            >
                              <FileText size={11} /> {att.name}
                            </span>
                          ),
                        )}
                      </div>
                    ) : null}
                    <div className="whitespace-pre-wrap break-words">{msg.content}</div>
                    <div className="mt-1 text-right text-[10px] text-indigo-200">
                      {msg.createdAt}
                    </div>
                  </div>
                </div>
              ) : (
                <div key={msg.id} className="flex items-start gap-2.5">
                  <div className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-gradient-to-br from-indigo-600 to-violet-600 text-white shadow-sm">
                    <Sparkles size={14} />
                  </div>
                  <div className="min-w-0 max-w-[92%] flex-1">
                    <div className="mb-1 flex items-center gap-2">
                      <span className="text-xs font-semibold text-slate-800">
                        {msg.engineLabel ?? "AI"}
                      </span>
                      <span className="text-[10px] text-slate-400">{msg.createdAt}</span>
                      {msg.status === "streaming" ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-indigo-50 px-2 py-0.5 text-[10px] font-medium text-indigo-600">
                          <Loader2 size={10} className="animate-spin" /> 思考与输出中
                        </span>
                      ) : msg.status === "error" ? (
                        <span className="rounded-full bg-rose-50 px-2 py-0.5 text-[10px] font-medium text-rose-600">
                          执行出错
                        </span>
                      ) : null}
                    </div>

                    <div className="min-w-0 rounded-2xl rounded-tl-sm border border-slate-200 bg-white px-4 py-3 shadow-card">
                      {msg.content ? (
                        <MarkdownView content={msg.content} compact />
                      ) : (
                        <p className="text-xs text-slate-500">
                          {msg.statusText || "正在等待回复…"}
                        </p>
                      )}
                      {msg.status === "streaming" && msg.content && msg.statusText ? (
                        <p className="mt-2 text-[11px] text-slate-400">{msg.statusText}</p>
                      ) : null}

                      {msg.toolCallsLog.length > 0 ? (
                        <div className="mt-2.5 flex flex-wrap items-center gap-1.5 border-t border-slate-100 pt-2">
                          <span className="inline-flex items-center gap-1 text-[11px] text-slate-400">
                            <Wrench size={11} /> 已调用工具：
                          </span>
                          {msg.toolCallsLog.map((tc, idx) => (
                            <span
                              key={`${tc.tool}-${idx}`}
                              title={tc.summary}
                              className={cn(
                                "inline-flex items-center rounded-md px-2 py-0.5 text-[10.5px]",
                                tc.status === "error"
                                  ? "bg-rose-50 text-rose-600"
                                  : "bg-emerald-50 text-emerald-700",
                              )}
                            >
                              {tc.tool}
                            </span>
                          ))}
                        </div>
                      ) : null}

                      {msg.linkedTaskIds.length > 0 ? (
                        <div className="mt-2 flex flex-wrap items-center gap-1.5 border-t border-slate-100 pt-2">
                          <span className="text-[11px] text-slate-400">关联任务：</span>
                          {msg.linkedTaskIds.map((tid) => (
                            <button
                              key={tid}
                              type="button"
                              onClick={() => onNavigateToTasks?.(tid)}
                              className="inline-flex items-center gap-1 rounded-md border border-indigo-200 bg-indigo-50/70 px-2 py-0.5 font-mono text-[11px] text-indigo-700 transition hover:bg-indigo-100"
                            >
                              {tid.slice(0, 8)} <ExternalLink size={10} />
                            </button>
                          ))}
                        </div>
                      ) : null}

                      {msg.status === "done" && msg.content ? (
                        <div className="mt-2.5 flex flex-wrap items-center justify-end gap-1.5 border-t border-slate-100 pt-2 text-[11px]">
                          <button
                            type="button"
                            onClick={() => handleCopy(msg)}
                            className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-slate-500 hover:bg-slate-100 hover:text-indigo-600"
                          >
                            {copiedId === msg.id ? (
                              <>
                                <Check size={11} className="text-emerald-600" /> 已复制
                              </>
                            ) : (
                              <>
                                <Copy size={11} /> 复制
                              </>
                            )}
                          </button>
                          <button
                            type="button"
                            onClick={() => void handleConvertToTask(msg)}
                            className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-slate-500 hover:bg-slate-100 hover:text-indigo-600"
                          >
                            <ListPlus size={11} /> 转存待办
                          </button>
                          <button
                            type="button"
                            onClick={() => void handleSaveToKnowledge(msg)}
                            className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-slate-500 hover:bg-slate-100 hover:text-indigo-600"
                          >
                            <BookOpen size={11} /> 存入知识库
                          </button>
                        </div>
                      ) : null}
                    </div>
                  </div>
                </div>
              ),
            )
          )}
          <div ref={messagesEndRef} />
        </div>

        {/* 底部继续对话输入区 */}
        <div className="border-t border-slate-200 bg-white px-5 py-3">
          {/* AI 工具 / 数字员工选择 */}
          <div className="mb-2 flex flex-wrap items-center gap-1.5">
            <div className="inline-flex items-center rounded-lg bg-slate-100 p-0.5 text-[11px]">
              <button
                type="button"
                onClick={() => setEngineGroup("tools")}
                className={cn(
                  "rounded-md px-2 py-0.5 font-medium transition",
                  engineGroup === "tools"
                    ? "bg-white text-indigo-700 shadow-sm"
                    : "text-slate-600",
                )}
              >
                AI / CLI
              </button>
              <button
                type="button"
                onClick={() => setEngineGroup("employees")}
                className={cn(
                  "inline-flex items-center gap-1 rounded-md px-2 py-0.5 font-medium transition",
                  engineGroup === "employees"
                    ? "bg-white text-indigo-700 shadow-sm"
                    : "text-slate-600",
                )}
              >
                <Bot size={11} /> 数字员工
              </button>
            </div>

            {engineGroup === "tools" ? (
              <>
                {!hasCloudTool ? (
                  <button
                    type="button"
                    onClick={() => setSelectedTool("cloud_llm")}
                    className={cn(
                      "inline-flex items-center gap-1 rounded-lg border px-2 py-0.5 text-[11px] font-medium transition",
                      selectedTool === "cloud_llm"
                        ? "border-indigo-500 bg-indigo-600 text-white"
                        : "border-slate-200 bg-white text-slate-700 hover:border-indigo-300",
                    )}
                  >
                    <Cloud size={11} /> 云端大模型
                  </button>
                ) : null}
                {tools.map((tool) => {
                  const active = selectedTool === tool.key;
                  const Icon = toolModeIcon(tool);
                  return (
                    <button
                      key={tool.key}
                      type="button"
                      onClick={() => setSelectedTool(tool.key)}
                      className={cn(
                        "inline-flex items-center gap-1 rounded-lg border px-2 py-0.5 text-[11px] font-medium transition",
                        active
                          ? "border-indigo-500 bg-indigo-600 text-white shadow-sm"
                          : "border-slate-200 bg-white text-slate-700 hover:border-indigo-300",
                      )}
                    >
                      <Icon size={11} /> {tool.name}
                    </button>
                  );
                })}
              </>
            ) : (
              employees.map((emp) => {
                const active = (activeEmployee?.id ?? "") === emp.id;
                return (
                  <button
                    key={emp.id}
                    type="button"
                    onClick={() => setSelectedEmployeeId(emp.id)}
                    className={cn(
                      "inline-flex items-center gap-1 rounded-lg border px-2 py-0.5 text-[11px] font-medium transition",
                      active
                        ? "border-indigo-500 bg-indigo-600 text-white shadow-sm"
                        : "border-slate-200 bg-white text-slate-700 hover:border-indigo-300",
                    )}
                  >
                    @{emp.name}
                  </button>
                );
              })
            )}

            <div className="ml-auto flex items-center gap-1">
              <button
                type="button"
                onClick={() => void pickFiles()}
                className="inline-flex items-center gap-1 rounded-lg px-2 py-0.5 text-[11px] text-slate-500 hover:bg-slate-100 hover:text-indigo-600"
              >
                <ImagePlus size={12} /> 附件
              </button>
              <button
                type="button"
                onClick={() => void pickWorkDir()}
                className={cn(
                  "inline-flex items-center gap-1 rounded-lg px-2 py-0.5 text-[11px] transition",
                  workDir
                    ? "bg-indigo-50 text-indigo-700"
                    : "text-slate-500 hover:bg-slate-100 hover:text-indigo-600",
                )}
                title={workDir || "绑定本地项目目录（可选）"}
              >
                <FolderOpen size={12} />
                {workDir ? workDir.split(/[\\/]/).pop() : "绑定目录"}
              </button>
              {workDir ? (
                <button
                  type="button"
                  onClick={() => setWorkDir("")}
                  className="rounded p-0.5 text-slate-400 hover:text-slate-600"
                >
                  <X size={11} />
                </button>
              ) : null}
            </div>
          </div>

          {attachments.length > 0 ? (
            <div className="mb-2 flex flex-wrap items-center gap-1.5">
              {attachments.map((att) => (
                <span
                  key={att.id}
                  className="inline-flex items-center gap-1 rounded-lg border border-indigo-200 bg-indigo-50/70 px-2 py-0.5 text-[11px] text-indigo-800"
                >
                  {att.previewUrl ? (
                    <img
                      src={att.previewUrl}
                      alt={att.name}
                      className="h-4 w-4 rounded object-cover"
                    />
                  ) : (
                    <FileText size={11} />
                  )}
                  <span className="max-w-[160px] truncate">{att.name}</span>
                  <button
                    type="button"
                    onClick={() =>
                      setAttachments((prev) => prev.filter((x) => x.id !== att.id))
                    }
                    className="text-indigo-400 hover:text-rose-600"
                  >
                    <X size={11} />
                  </button>
                </span>
              ))}
            </div>
          ) : null}

          {saved.status && <p role="status" className="mb-1 text-xs text-slate-500">{saved.status}</p>}
          <div className="flex items-end gap-2">
            <textarea
              ref={inputRef}
              rows={3}
              value={draft}
              readOnly={!!activeRequestId && !activeSessionId}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={handleKeyDown}
              onPaste={handlePaste}
              placeholder={`继续向 ${currentEngineLabel} 提问…（Enter 发送，Shift+Enter 换行，支持粘贴截图/拖拽文件）`}
              className="flex-1 resize-none rounded-xl border border-slate-200 bg-slate-50 px-3.5 py-2.5 text-xs leading-5 text-slate-800 outline-none transition placeholder:text-slate-400 focus:border-indigo-400 focus:bg-white focus:ring-2 focus:ring-indigo-100"
            />
            {activeRequestId ? (
              <button
                type="button"
                onClick={() => void handleAbort()}
                className="inline-flex h-10 items-center gap-1.5 rounded-xl bg-rose-600 px-4 text-xs font-medium text-white shadow-sm hover:bg-rose-700"
              >
                <Square size={12} /> 停止
              </button>
            ) : (
              <PrimaryButton
                onClick={() => void handleSend()}
                disabled={!draft.trim() && attachments.length === 0}
                className="h-10 px-4"
              >
                <Send size={14} /> 发送
              </PrimaryButton>
            )}
          </div>
        </div>
      </section>
    </div>
  );
}
