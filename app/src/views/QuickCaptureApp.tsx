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
} from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { writeText as writeClipboardText } from "@tauri-apps/plugin-clipboard-manager";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  AppWindow,
  BookOpen,
  Bot,
  Check,
  CheckCircle2,
  ClipboardCheck,
  Cloud,
  Copy,
  Database,
  ExternalLink,
  FileText,
  FolderOpen,
  History,
  ImagePlus,
  ListPlus,
  Loader2,
  MessageSquare,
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
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  AttachmentInput,
  Bootstrap,
  ChatToolCallLog,
  DigitalEmployee,
  QuickChatMessage,
  QuickChatSession,
  ToolInfo,
} from "../lib/types";
import { cn, errText } from "../lib/utils";

type PanelMode = "chat" | "todo";
type EngineGroup = "tools" | "employees";

interface StagedAttachment {
  id: string;
  name: string;
  kind: "image" | "file";
  size?: number;
  previewUrl?: string;
  input: AttachmentInput;
}

interface QuickMessage {
  id: string;
  requestId?: string;
  role: "user" | "assistant";
  content: string;
  statusText?: string;
  engineLabel?: string;
  status?: "streaming" | "done" | "error" | "aborted";
  attachments?: Array<{ name: string; kind: "image" | "file"; previewUrl?: string }>;
  toolCallsLog?: ChatToolCallLog[];
  linkedTaskIds?: string[];
  promptForSave?: string;
  createdAt?: string;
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

const ACTIVE_SESSION_STORAGE_KEY = "ws.quick.activeSessionId";

function toolBadgeMeta(tool: ToolInfo): {
  label: string;
  icon: typeof Terminal;
  color: string;
} {
  const mode = tool.mode.toLowerCase();
  if (mode === "cloud" || tool.key === "cloud_llm") {
    return {
      label: "云端",
      icon: Cloud,
      color: "bg-violet-100 text-violet-700 border-violet-200",
    };
  }
  if (mode === "gui" || mode === "desktop") {
    return {
      label: "应用",
      icon: AppWindow,
      color: "bg-sky-100 text-sky-700 border-sky-200",
    };
  }
  return {
    label: "CLI",
    icon: Terminal,
    color: "bg-emerald-100 text-emerald-700 border-emerald-200",
  };
}

function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(new Error("读取粘贴文件失败"));
    reader.readAsDataURL(file);
  });
}

function formatBytes(size?: number): string {
  if (!size || size <= 0) return "";
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

function extractTitle(content: string): string {
  const firstLine =
    content
      .split(/\r?\n/)
      .map((l) => l.trim())
      .find((l) => l.length > 0) ?? "快捷记录";
  const cleaned = firstLine.replace(/^#+\s*/, "").trim();
  if (cleaned.length <= 42) return cleaned || "快捷记录";
  return `${cleaned.slice(0, 42)}…`;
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

function mapDbMessages(list: QuickChatMessage[]): QuickMessage[] {
  let lastUserPrompt = "";
  return list.map((m) => {
    if (m.role === "user") {
      lastUserPrompt = m.content;
    }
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
      attachments: m.attachments?.map((a) => ({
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

export default function QuickCaptureApp() {
  const [bootstrap, setBootstrap] = useState<Bootstrap | null>(null);
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [panelMode, setPanelMode] = useState<PanelMode>("chat");
  const [engineGroup, setEngineGroup] = useState<EngineGroup>("tools");
  const [selectedTool, setSelectedTool] = useState<string>("");
  const [selectedEmployeeId, setSelectedEmployeeId] = useState<string>("");
  const [enableWorkspaceMcp, setEnableWorkspaceMcp] = useState<boolean>(true);

  const [sessions, setSessions] = useState<QuickChatSession[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(() => {
    const saved = window.localStorage.getItem(ACTIVE_SESSION_STORAGE_KEY);
    return saved && saved.trim() ? saved : null;
  });
  const [showHistory, setShowHistory] = useState<boolean>(false);
  const [historySearch, setHistorySearch] = useState<string>("");
  const [historyTargetFilter, setHistoryTargetFilter] = useState<string>("all");

  const [messages, setMessages] = useState<QuickMessage[]>([]);
  const [activeRequestId, setActiveRequestId] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const [content, setContent] = useState("");
  const [workDir, setWorkDir] = useState("");
  const [priority, setPriority] = useState<number>(1);
  const [attachments, setAttachments] = useState<StagedAttachment[]>([]);
  const [dragging, setDragging] = useState(false);
  const [savingTodo, setSavingTodo] = useState(false);
  const [toast, setToast] = useState<{
    text: string;
    tone: "info" | "success" | "error";
    taskId?: string;
  } | null>(null);

  const [inputHeight, setInputHeight] = useState<number>(() => {
    const saved = Number(window.localStorage.getItem("ws.quick.inputHeight"));
    return Number.isFinite(saved) && saved >= 56 && saved <= 260 ? saved : 78;
  });

  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const chatEndRef = useRef<HTMLDivElement | null>(null);
  const activeSessionIdRef = useRef<string | null>(activeSessionId);
  activeSessionIdRef.current = activeSessionId;

  const historyRequest = useRef(0);
  const composerKey = useRef("");
  composerKey.current = JSON.stringify([bootstrap?.workspaceRoot, panelMode, activeSessionId]);
  const saved = useSavedDraft({
    kind: "quick", scope: JSON.stringify([panelMode, panelMode === "chat" ? activeSessionId : null]),
    workspace: bootstrap?.workspaceRoot,
    title: panelMode === "chat" ? (sessions.find(s => s.id === activeSessionId)?.title ?? "新对话") : "随手记",
    value: { content, attachments, priority }, empty: !content.trim() && !attachments.length,
    reset: () => { setContent(""); setAttachments([]); setPriority(1); },
    restore: data => { setContent(data.content); setAttachments(data.attachments); setPriority(data.priority); },
  });

  const showToast = useCallback(
    (text: string, tone: "info" | "success" | "error" = "info", taskId?: string) => {
      setToast({ text, tone, taskId });
    },
    [],
  );

  const selectSession = useCallback(
    async (session: QuickChatSession | null) => {
      const request = ++historyRequest.current;
      setMessages([]);
      setActiveRequestId(null);
      if (!session) {
        setActiveSessionId(null);
        window.localStorage.removeItem(ACTIVE_SESSION_STORAGE_KEY);
        setMessages([]);
        return;
      }
      setActiveSessionId(session.id);
      window.localStorage.setItem(ACTIVE_SESSION_STORAGE_KEY, session.id);
      setEnableWorkspaceMcp(session.enableWorkspaceMcp);
      setWorkDir(session.workDir ?? "");
      if (session.targetType === "employee" && session.employeeId) {
        setEngineGroup("employees");
        setSelectedEmployeeId(session.employeeId);
      } else if (session.toolKey) {
        setEngineGroup("tools");
        setSelectedTool(session.toolKey);
      }
      try {
        const rows = await api.getQuickChatMessages(session.id, 100);
        if (request !== historyRequest.current) return;
        setMessages(mapDbMessages(rows));
      } catch (error) {
        showToast(errText(error), "error");
      }
    },
    [showToast],
  );

  const refreshSessions = useCallback(
    async (restoreSaved = false) => {
      try {
        const list = await api.listQuickChatSessions({ limit: 100 });
        setSessions(list);
        if (restoreSaved) {
          const currentId = activeSessionIdRef.current;
          const found = currentId ? list.find((s) => s.id === currentId) : null;
          if (found) {
            const request = ++historyRequest.current;
            const rows = await api.getQuickChatMessages(found.id, 100);
            if (request !== historyRequest.current || activeSessionIdRef.current !== found.id) return;
            setMessages(mapDbMessages(rows));
            setEnableWorkspaceMcp(found.enableWorkspaceMcp);
            setWorkDir(found.workDir ?? "");
          } else if (currentId) {
            setActiveSessionId(null);
            window.localStorage.removeItem(ACTIVE_SESSION_STORAGE_KEY);
          }
        }
      } catch {
        // 静默忽略列表刷新偶发异常
      }
    },
    [],
  );

  const loadContext = useCallback(
    async (restoreSaved = false) => {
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
          if (
            bs.quickCapture.defaultTool &&
            bs.tools.some((t) => t.key === bs.quickCapture.defaultTool)
          ) {
            return bs.quickCapture.defaultTool;
          }
          return bs.tools[0]?.key ?? "cloud_llm";
        });
        setSelectedEmployeeId((prev) => {
          if (prev && emps.some((e) => e.id === prev)) return prev;
          return emps[0]?.id ?? "";
        });
        await refreshSessions(restoreSaved);
      } catch (error) {
        showToast(errText(error), "error");
      }
    },
    [refreshSessions, showToast],
  );

  useEffect(() => {
    void loadContext(true);
  }, [loadContext]);

  useTauriEvent("workspace-changed", () => {
    historyRequest.current += 1;
    setMessages([]);
    setWorkDir("");
    setActiveRequestId(null);
    setActiveSessionId(null);
    setBootstrap(null);
    window.localStorage.removeItem(ACTIVE_SESSION_STORAGE_KEY);
    void loadContext(false);
  });

  useTauriEvent("quick-capture-opened", () => {
    void loadContext(false);
    window.setTimeout(() => textareaRef.current?.focus(), 60);
  });

  useTauriEvent("quick-chat-sessions-changed", () => {
    void refreshSessions(false);
  });

  useTauriEvent<QuickChatStreamEvent>("quick-chat-event", (ev) => {
    setMessages((prev) =>
      prev.map((m) => {
        const matched =
          m.requestId === ev.requestId ||
          m.id === ev.requestId ||
          (ev.messageId && m.id === ev.messageId);
        if (!matched) return m;
        if (ev.kind === "status") {
          if (m.status && m.status !== "streaming") return m;
          return {
            ...m,
            statusText: ev.content,
            engineLabel: ev.engineLabel ?? m.engineLabel,
            status: "streaming",
          };
        }
        if (ev.kind === "chunk") {
          if (m.status && m.status !== "streaming") return m;
          return {
            ...m,
            content: ev.content,
            engineLabel: ev.engineLabel ?? m.engineLabel,
            status: "streaming",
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
    chatEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages]);

  useEffect(() => {
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === "Escape") {
        e.preventDefault();
        if (showHistory) {
          setShowHistory(false);
        } else {
          void api.hideQuickCapture();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [showHistory]);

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

  const filteredSessions = useMemo(() => {
    const kw = historySearch.trim().toLowerCase();
    return sessions.filter((s) => {
      if (historyTargetFilter !== "all") {
        if (historyTargetFilter.startsWith("tool:")) {
          const tk = historyTargetFilter.slice(5);
          if (s.targetType !== "tool" || s.toolKey !== tk) return false;
        } else if (historyTargetFilter.startsWith("emp:")) {
          const eid = historyTargetFilter.slice(4);
          if (s.targetType !== "employee" || s.employeeId !== eid) return false;
        }
      }
      if (!kw) return true;
      return (
        s.title.toLowerCase().includes(kw) ||
        s.lastPreview.toLowerCase().includes(kw) ||
        s.engineLabel.toLowerCase().includes(kw) ||
        s.createdAt.toLowerCase().includes(kw)
      );
    });
  }, [sessions, historySearch, historyTargetFilter]);

  const groupedSessions = useMemo(() => {
    const map = new Map<string, QuickChatSession[]>();
    for (const s of filteredSessions) {
      const dk = dateKeyOf(s.createdAt);
      const arr = map.get(dk);
      if (arr) arr.push(s);
      else map.set(dk, [s]);
    }
    return Array.from(map.entries());
  }, [filteredSessions]);

  const addFilesFromBrowser = useCallback(
    async (files: FileList | File[]) => {
      const at = composerKey.current;
      const list = Array.from(files);
      if (list.length === 0) return;
      setToast(null);
      const added: StagedAttachment[] = [];
      for (const file of list) {
        if (file.size > 15 * 1024 * 1024) {
          showToast(`文件「${file.name}」超过 15 MB 上限，已跳过`, "error");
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
            size: file.size,
            previewUrl: isImage ? dataUrl : undefined,
            input: {
              name: file.name || fallbackName,
              dataBase64: dataUrl,
            },
          });
        } catch (err) {
          showToast(errText(err), "error");
        }
      }
      if (at !== composerKey.current) return;
      if (added.length > 0) {
        setAttachments((prev) => [...prev, ...added]);
      }
    },
    [showToast],
  );

  const handlePaste = useCallback(
    async (e: ClipboardEvent<HTMLTextAreaElement>) => {
      const pastedFiles: File[] = [];
      const directFiles = Array.from(e.clipboardData?.files ?? []);
      if (directFiles.length > 0) {
        pastedFiles.push(...directFiles);
      } else {
        const items = e.clipboardData?.items;
        if (items) {
          for (const item of Array.from(items)) {
            if (item.kind === "file") {
              const f = item.getAsFile();
              if (f) pastedFiles.push(f);
            }
          }
        }
      }
      if (pastedFiles.length > 0) {
        e.preventDefault();
        await addFilesFromBrowser(pastedFiles);
      }
    },
    [addFilesFromBrowser],
  );

  const handleDrop = useCallback(
    async (e: DragEvent<HTMLDivElement>) => {
      e.preventDefault();
      setDragging(false);
      if (e.dataTransfer?.files?.length) {
        await addFilesFromBrowser(e.dataTransfer.files);
      }
    },
    [addFilesFromBrowser],
  );

  const pickLocalFiles = async () => {
    try {
      const targetComposer = composerKey.current;
      const picked = await openDialog({
        multiple: true,
        title: "选择要附加的图片或文件",
      });
      if (!picked || targetComposer !== composerKey.current) return;
      const paths = Array.isArray(picked) ? picked : [picked];
      const next: StagedAttachment[] = paths.map((p) => {
        const name = p.split(/[\\/]/).pop() || p;
        const isImage = /\.(png|jpe?g|webp|gif|bmp)$/i.test(name);
        return {
          id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
          name,
          kind: isImage ? "image" : "file",
          input: { name, path: p },
        };
      });
      setAttachments((prev) => [...prev, ...next]);
    } catch (error) {
      showToast(errText(error), "error");
    }
  };

  const pickWorkDir = async () => {
    try {
      const targetComposer = composerKey.current;
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择绑定工作目录（可选）",
      });
      if (targetComposer === composerKey.current && typeof picked === "string") setWorkDir(picked);
    } catch (error) {
      showToast(errText(error), "error");
    }
  };

  const startResizeInput = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      e.preventDefault();
      const startY = e.clientY;
      const startH = inputHeight;
      let latestH = startH;
      const onMove = (ev: MouseEvent) => {
        latestH = Math.min(260, Math.max(56, startH + (startY - ev.clientY)));
        setInputHeight(latestH);
      };
      const onUp = () => {
        window.localStorage.setItem("ws.quick.inputHeight", String(Math.round(latestH)));
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [inputHeight],
  );

  const handleToggleWorkspaceMcp = async () => {
    const next = !enableWorkspaceMcp;
    setEnableWorkspaceMcp(next);
    if (activeSessionId) {
      await api
        .updateQuickChatSession(activeSessionId, { enableWorkspaceMcp: next })
        .catch(() => undefined);
    }
  };

  const handleStartNewSession = () => {
    historyRequest.current += 1;
    if (activeRequestId) void handleAbort();
    setActiveSessionId(null);
    window.localStorage.removeItem(ACTIVE_SESSION_STORAGE_KEY);
    setMessages([]);
    setToast(null);
    setShowHistory(false);
    window.setTimeout(() => textareaRef.current?.focus(), 40);
  };

  const handleDeleteSession = async (session: QuickChatSession) => {
    try {
      await api.deleteQuickChatSession(session.id);
      if (activeSessionIdRef.current === session.id) {
        historyRequest.current += 1;
        setActiveSessionId(null);
        window.localStorage.removeItem(ACTIVE_SESSION_STORAGE_KEY);
        setMessages([]);
      }
      await refreshSessions(false);
    } catch (error) {
      showToast(errText(error), "error");
    }
  };

  const handleAskDirect = async () => {
    if (activeRequestId) return;
    const trimmed = content.trim();
    if (!trimmed && attachments.length === 0) {
      showToast("请输入提问内容或粘贴图片/附件", "error");
      textareaRef.current?.focus();
      return;
    }

    const requestId = `qc-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    const userPrompt =
      trimmed || `请结合附带的 ${attachments.length} 个文件直接解答与分析。`;

    const history = messages
      .filter((m) => m.status !== "error" && m.content.trim().length > 0)
      .slice(-12)
      .map((m) => ({ role: m.role, content: m.content }));

    const userMsg: QuickMessage = {
      id: `${requestId}-u`,
      role: "user",
      content: userPrompt,
      attachments: attachments.map((a) => ({
        name: a.name,
        kind: a.kind,
        previewUrl: a.previewUrl,
      })),
    };
    const assistantMsg: QuickMessage = {
      id: requestId,
      requestId,
      role: "assistant",
      content: "",
      engineLabel: currentEngineLabel,
      status: "streaming",
      promptForSave: userPrompt,
    };

    const at = composerKey.current;
    const finish = saved.submission();
    const stagedInputs = attachments.map((a) => a.input);
    setMessages((prev) => [...prev, userMsg, assistantMsg]);
    setToast(null);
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
      if (composerKey.current !== at) return;
      if (unchanged) {
        setContent("");
        setAttachments([]);
      }
      setActiveSessionId(launched.sessionId);
      window.localStorage.setItem(ACTIVE_SESSION_STORAGE_KEY, launched.sessionId);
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

  const handleSaveTodoOnly = async () => {
    const trimmed = content.trim();
    if (!trimmed && attachments.length === 0) {
      showToast("请输入待办内容或附加文件", "error");
      return;
    }
    if (savingTodo) return;
    const finish = saved.submission();
    setSavingTodo(true);
    setToast(null);
    try {
      const title = trimmed ? extractTitle(trimmed) : `附件待办：${attachments[0]?.name}`;
      const created = await api.createTask({
        title,
        description: trimmed || `包含 ${attachments.length} 个附件`,
        assignedTool: activeTool?.key ?? null,
        autoRun: false,
        priority,
        workDir: workDir.trim() || null,
        tags: ["随手记"],
      });
      if (attachments.length > 0) {
        try {
          await api.saveTaskAttachments(created.id, attachments.map((a) => a.input));
        } catch (error) {
          if (!finish()) return;
          setContent("");
          setAttachments([]);
          showToast(`待办已记录，附件上传失败，请编辑原任务补传：${errText(error)}`, "error", created.id);
          return;
        }
      }
      if (!finish()) return;
      setContent("");
      setAttachments([]);
      showToast(`已记录待办「${title}」`, "success", created.id);
    } catch (error) {
      showToast(errText(error), "error");
    } finally {
      setSavingTodo(false);
    }
  };

  const handleCopyReply = (msg: QuickMessage) => {
    writeClipboardText(msg.content)
      .then(() => {
        setCopiedId(msg.id);
        window.setTimeout(() => setCopiedId((c) => (c === msg.id ? null : c)), 1500);
      })
      .catch(() => showToast("复制失败", "error"));
  };

  const handleConvertReplyToTask = async (msg: QuickMessage) => {
    try {
      const title = extractTitle(msg.promptForSave || msg.content);
      const created = await api.createTask({
        title,
        description: `【原提问】\n${msg.promptForSave ?? ""}\n\n【${msg.engineLabel ?? "AI"} 回复】\n${msg.content}`,
        assignedTool: activeTool?.key ?? null,
        autoRun: false,
        priority: 1,
        workDir: workDir.trim() || null,
        tags: ["悬浮对话转存"],
      });
      showToast(`已转存为待办「${title}」`, "success", created.id);
    } catch (error) {
      showToast(errText(error), "error");
    }
  };

  const handleSaveReplyToKnowledge = async (msg: QuickMessage) => {
    try {
      const title = extractTitle(msg.promptForSave || msg.content);
      const doc = await api.createDocument("knowledge", title, ["悬浮对话"]);
      const body = `# ${title}\n\n## 提问\n${msg.promptForSave ?? ""}\n\n## ${msg.engineLabel ?? "AI"} 回答\n${msg.content}\n`;
      await api.saveDocument(doc.relPath, body);
      showToast(`已保存到知识库《${title}》`, "success");
    } catch (error) {
      showToast(errText(error), "error");
    }
  };

  const handleTextareaKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      e.preventDefault();
      if (panelMode === "chat") {
        void handleAskDirect();
      } else {
        void handleSaveTodoOnly();
      }
    }
  };

  return (
    <div
      className="flex h-screen w-screen items-center justify-center bg-transparent p-2 select-none"
      onDragOver={(e) => {
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDragging(false);
      }}
      onDrop={(e) => void handleDrop(e)}
    >
      <div
        className={cn(
          "relative flex h-full w-full flex-col overflow-hidden rounded-2xl border bg-white/95 shadow-[0_24px_64px_-12px_rgba(15,23,42,0.35)] backdrop-blur-xl transition-all",
          dragging
            ? "border-indigo-500 ring-4 ring-indigo-500/20"
            : "border-slate-200/90",
        )}
      >
        {/* 边缘隐形缩放热区 + 右下角斜纹缩放手柄 */}
        <div
          onMouseDown={() => void getCurrentWindow().startResizeDragging("West")}
          className="absolute bottom-3 left-0 top-3 z-20 w-1.5 cursor-ew-resize"
        />
        <div
          onMouseDown={() => void getCurrentWindow().startResizeDragging("East")}
          className="absolute bottom-3 right-0 top-3 z-20 w-1.5 cursor-ew-resize"
        />
        <div
          onMouseDown={() => void getCurrentWindow().startResizeDragging("South")}
          className="absolute bottom-0 left-3 right-3 z-20 h-1.5 cursor-ns-resize"
        />
        <div
          onMouseDown={() => void getCurrentWindow().startResizeDragging("SouthEast")}
          title="拖拽调整悬浮窗大小"
          className="absolute bottom-0 right-0 z-30 flex h-4 w-4 cursor-nwse-resize items-end justify-end p-0.5 text-slate-400/80 hover:text-indigo-600"
        >
          <svg viewBox="0 0 10 10" className="h-2.5 w-2.5" aria-hidden="true">
            <path
              d="M9 1L1 9M9 5L5 9M9 8.5L8.5 9"
              stroke="currentColor"
              strokeWidth="1.3"
              strokeLinecap="round"
            />
          </svg>
        </div>

        {/* 顶部拖拽栏 + 模式切换 */}
        <div
          data-tauri-drag-region
          className="flex shrink-0 items-center justify-between gap-2 border-b border-slate-100 bg-gradient-to-r from-slate-50/90 via-white to-indigo-50/40 px-3.5 py-2 cursor-grab active:cursor-grabbing"
        >
          <div className="flex items-center gap-1.5 min-w-0" data-tauri-drag-region>
            {panelMode === "chat" ? (
              <button
                type="button"
                onClick={() => setShowHistory((v) => !v)}
                className={cn(
                  "inline-flex items-center gap-1 rounded-lg border px-2 py-1 text-[11px] font-medium transition",
                  showHistory
                    ? "border-indigo-300 bg-indigo-50 text-indigo-700"
                    : "border-slate-200 bg-white text-slate-600 hover:border-indigo-300 hover:text-indigo-700",
                )}
                title="展开/收起历史对话记录"
              >
                <History size={12} />
                <span>记录</span>
                {sessions.length > 0 ? (
                  <span className="rounded bg-slate-100 px-1 text-[9.5px] text-slate-500">
                    {sessions.length}
                  </span>
                ) : null}
              </button>
            ) : (
              <div className="flex h-6 w-6 items-center justify-center rounded-lg bg-gradient-to-br from-indigo-600 to-violet-600 text-white shadow-sm">
                <Sparkles size={13} />
              </div>
            )}
            <span className="truncate text-xs font-semibold tracking-tight text-slate-900">
              {panelMode === "chat" && activeSession
                ? activeSession.title
                : "WorkSinan 悬浮助手"}
            </span>
          </div>

          <div className="flex shrink-0 items-center gap-1 rounded-xl bg-slate-100/90 p-0.5">
            <button
              type="button"
              onClick={() => setPanelMode("chat")}
              className={cn(
                "inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium transition",
                panelMode === "chat"
                  ? "bg-white text-indigo-700 shadow-sm"
                  : "text-slate-600 hover:text-slate-900",
              )}
            >
              <MessageSquare size={11} /> AI 快捷对话
            </button>
            <button
              type="button"
              onClick={() => setPanelMode("todo")}
              className={cn(
                "inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium transition",
                panelMode === "todo"
                  ? "bg-white text-indigo-700 shadow-sm"
                  : "text-slate-600 hover:text-slate-900",
              )}
            >
              <ClipboardCheck size={11} /> 随手记待办
            </button>
          </div>

          <div className="flex shrink-0 items-center gap-1">
            {panelMode === "chat" ? (
              <>
                <button
                  type="button"
                  onClick={handleStartNewSession}
                  className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-white px-2 py-1 text-[11px] font-medium text-slate-600 transition hover:border-indigo-300 hover:text-indigo-700"
                  title="新建一段持久化对话"
                >
                  <Plus size={12} /> 新对话
                </button>
                <button
                  type="button"
                  onClick={() => {
                    void api.focusMainWindow("chat", null, activeSessionId);
                    void api.hideQuickCapture();
                  }}
                  className="rounded-lg p-1.5 text-slate-400 transition hover:bg-slate-100 hover:text-indigo-600"
                  title="在主窗口「AI 私聊记录」中查看与续聊"
                >
                  <ExternalLink size={13} />
                </button>
              </>
            ) : null}
            <button
              type="button"
              onClick={() => void api.hideQuickCapture()}
              className="rounded-lg p-1.5 text-slate-400 transition hover:bg-slate-100 hover:text-slate-700"
              title="隐藏悬浮窗 (Esc)，聊天记录已自动保存"
            >
              <X size={15} />
            </button>
          </div>
        </div>

        {/* 主体区域（对话模式支持左侧可折叠历史抽屉） */}
        {panelMode === "chat" ? (
          <div className="relative flex min-h-0 flex-1 overflow-hidden">
            {/* 左侧可折叠历史记录抽屉 */}
            {showHistory ? (
              <aside className="flex w-60 shrink-0 flex-col border-r border-slate-200/80 bg-slate-50/95">
                <div className="space-y-1.5 border-b border-slate-200/70 p-2.5">
                  <div className="relative">
                    <Search
                      size={11}
                      className="pointer-events-none absolute left-2 top-1/2 -translate-y-1/2 text-slate-400"
                    />
                    <input
                      value={historySearch}
                      onChange={(e) => setHistorySearch(e.target.value)}
                      placeholder="搜索会话标题、内容、日期…"
                      className="w-full rounded-lg border border-slate-200 bg-white py-1 pl-6 pr-2 text-[11px] text-slate-700 outline-none focus:border-indigo-400"
                    />
                  </div>
                  <select
                    value={historyTargetFilter}
                    onChange={(e) => setHistoryTargetFilter(e.target.value)}
                    className="w-full rounded-lg border border-slate-200 bg-white px-2 py-1 text-[11px] text-slate-600 outline-none focus:border-indigo-400"
                  >
                    <option value="all">全部 AI 工具 / 数字员工</option>
                    <option value="tool:cloud_llm">云端大模型</option>
                    {tools
                      .filter((t) => t.key !== "cloud_llm")
                      .map((t) => (
                        <option key={t.key} value={`tool:${t.key}`}>
                          工具：{t.name}
                        </option>
                      ))}
                    {employees.map((emp) => (
                      <option key={emp.id} value={`emp:${emp.id}`}>
                        员工：@{emp.name}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="flex-1 overflow-y-auto p-2 space-y-3">
                  {groupedSessions.length === 0 ? (
                    <p className="py-8 text-center text-[11px] text-slate-400">
                      暂无匹配的历史会话
                    </p>
                  ) : (
                    groupedSessions.map(([dateStr, items]) => (
                      <div key={dateStr} className="space-y-1">
                        <div className="px-1.5 text-[10px] font-medium text-slate-400">
                          {formatDateHeading(dateStr)}
                        </div>
                        {items.map((sess) => {
                          const active = sess.id === activeSessionId;
                          return (
                            <div
                              key={sess.id}
                              onClick={() => {
                                void selectSession(sess);
                                setShowHistory(false);
                              }}
                              className={cn(
                                "group cursor-pointer rounded-xl border px-2.5 py-2 transition",
                                active
                                  ? "border-indigo-300 bg-indigo-50/90"
                                  : "border-transparent bg-white/70 hover:border-slate-200 hover:bg-white",
                              )}
                            >
                              <div className="flex items-start justify-between gap-1">
                                <span
                                  className={cn(
                                    "line-clamp-1 text-[11.5px] font-medium",
                                    active ? "text-indigo-900" : "text-slate-800",
                                  )}
                                >
                                  {sess.title}
                                </span>
                                <button
                                  type="button"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    void handleDeleteSession(sess);
                                  }}
                                  className="hidden shrink-0 rounded p-0.5 text-slate-400 hover:bg-rose-50 hover:text-rose-600 group-hover:inline-flex"
                                  title="删除该会话"
                                >
                                  <Trash2 size={11} />
                                </button>
                              </div>
                              {sess.lastPreview ? (
                                <p className="mt-0.5 line-clamp-1 text-[10px] text-slate-400">
                                  {sess.lastPreview}
                                </p>
                              ) : null}
                              <div className="mt-1 flex items-center justify-between gap-1 text-[9.5px] text-slate-400">
                                <span className="truncate rounded bg-slate-100 px-1.5 py-0.5 text-slate-600">
                                  {sess.engineLabel}
                                </span>
                                <span>{sess.messageCount} 条</span>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    ))
                  )}
                </div>
              </aside>
            ) : null}

            {/* 对话消息流 */}
            <div className="min-w-0 flex-1 overflow-y-auto px-4 py-3 space-y-3 select-text">
              {messages.length === 0 ? (
                <div className="flex h-full flex-col items-center justify-center text-center px-6">
                  <div className="flex h-11 w-11 items-center justify-center rounded-2xl bg-gradient-to-br from-indigo-50 to-violet-50 text-indigo-600 ring-1 ring-indigo-100">
                    <Sparkles size={20} />
                  </div>
                  <p className="mt-3 text-sm font-semibold text-slate-800">
                    持久化 AI 私聊 · 按需直连知识库与项目 MCP
                  </p>
                  <p className="mt-1 max-w-md text-[11.5px] leading-relaxed text-slate-500">
                    所有对话自动按 AI 工具、会话内容与创建日期留存，关闭悬浮窗不会丢失；开启底部「知识库 & MCP」后可直接查会议纪要、检索知识库或通过 MCP 修改项目配置。
                  </p>
                </div>
              ) : (
                messages.map((msg) =>
                  msg.role === "user" ? (
                    <div key={msg.id} className="flex justify-end">
                      <div className="max-w-[85%] rounded-2xl rounded-tr-sm bg-indigo-600 px-3.5 py-2.5 text-xs leading-relaxed text-white shadow-sm">
                        {msg.attachments && msg.attachments.length > 0 ? (
                          <div className="mb-2 flex flex-wrap gap-1.5">
                            {msg.attachments.map((att, idx) =>
                              att.kind === "image" && att.previewUrl ? (
                                <img
                                  key={idx}
                                  src={att.previewUrl}
                                  alt={att.name}
                                  className="h-14 w-16 rounded-lg border border-white/25 object-cover"
                                />
                              ) : (
                                <span
                                  key={idx}
                                  className="inline-flex items-center gap-1 rounded-md bg-white/15 px-2 py-0.5 text-[10.5px]"
                                >
                                  <FileText size={11} /> {att.name}
                                </span>
                              ),
                            )}
                          </div>
                        ) : null}
                        <p className="whitespace-pre-wrap break-words">{msg.content}</p>
                      </div>
                    </div>
                  ) : (
                    <div key={msg.id} className="flex justify-start">
                      <div className="w-full max-w-[92%] rounded-2xl rounded-tl-sm border border-slate-200/90 bg-slate-50/80 px-3.5 py-2.5 shadow-sm">
                        <div className="mb-1.5 flex items-center justify-between gap-2 text-[10.5px]">
                          <span className="inline-flex items-center gap-1 font-medium text-indigo-600">
                            <Sparkles size={11} />
                            {msg.engineLabel ?? "AI"}
                          </span>
                          {msg.status === "streaming" ? (
                            <span className="inline-flex items-center gap-1 text-slate-400">
                              <Loader2 size={11} className="animate-spin" /> 思考与输出中…
                            </span>
                          ) : msg.status === "error" ? (
                            <span className="text-rose-500">执行出错</span>
                          ) : null}
                        </div>

                        {msg.content ? (
                          <div
                            className={cn(
                              "prose prose-xs max-w-none [overflow-wrap:anywhere] [&_pre]:whitespace-pre-wrap [&_code]:whitespace-pre-wrap text-xs leading-relaxed",
                              msg.status === "error" ? "text-rose-700" : "text-slate-700",
                            )}
                          >
                            <ReactMarkdown remarkPlugins={[remarkGfm]}>
                              {msg.content}
                            </ReactMarkdown>
                          </div>
                        ) : (
                          <p className="text-[11.5px] text-slate-500 break-words">
                            {msg.statusText || "正在等待回复…"}
                          </p>
                        )}
                        {msg.status === "streaming" && msg.content && msg.statusText ? (
                          <p className="mt-1.5 text-[10.5px] text-slate-400 break-words">
                            {msg.statusText}
                          </p>
                        ) : null}

                        {/* 工具调用摘要 */}
                        {msg.toolCallsLog && msg.toolCallsLog.length > 0 ? (
                          <div className="mt-2 flex flex-wrap items-center gap-1 border-t border-slate-200/60 pt-1.5">
                            <Wrench size={10} className="text-slate-400" />
                            {msg.toolCallsLog.map((tc, idx) => (
                              <span
                                key={`${tc.tool}-${idx}`}
                                title={tc.summary}
                                className={cn(
                                  "inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px]",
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

                        {/* 关联任务快捷跳转 */}
                        {msg.linkedTaskIds && msg.linkedTaskIds.length > 0 ? (
                          <div className="mt-1.5 flex flex-wrap items-center gap-1">
                            <span className="text-[10px] text-slate-400">关联任务：</span>
                            {msg.linkedTaskIds.map((tid) => (
                              <button
                                key={tid}
                                type="button"
                                onClick={() => {
                                  void api.focusMainWindow("tasks", tid, null);
                                  void api.hideQuickCapture();
                                }}
                                className="inline-flex items-center gap-1 rounded border border-indigo-200 bg-indigo-50 px-1.5 py-0.5 font-mono text-[10px] text-indigo-700 hover:bg-indigo-100"
                              >
                                {tid.slice(0, 8)} <ExternalLink size={9} />
                              </button>
                            ))}
                          </div>
                        ) : null}

                        {msg.status === "done" && msg.content ? (
                          <div className="mt-2.5 flex flex-wrap items-center gap-1.5 border-t border-slate-200/70 pt-2">
                            <button
                              type="button"
                              onClick={() => handleCopyReply(msg)}
                              className="inline-flex items-center gap-1 rounded-md border border-slate-200 bg-white px-2 py-0.5 text-[10.5px] text-slate-600 transition hover:border-indigo-300 hover:text-indigo-700"
                            >
                              {copiedId === msg.id ? (
                                <>
                                  <Check size={11} className="text-emerald-600" /> 已复制
                                </>
                              ) : (
                                <>
                                  <Copy size={11} /> 复制回复
                                </>
                              )}
                            </button>
                            <button
                              type="button"
                              onClick={() => void handleConvertReplyToTask(msg)}
                              className="inline-flex items-center gap-1 rounded-md border border-slate-200 bg-white px-2 py-0.5 text-[10.5px] text-slate-600 transition hover:border-indigo-300 hover:text-indigo-700"
                            >
                              <ListPlus size={11} /> 转存为待办
                            </button>
                            <button
                              type="button"
                              onClick={() => void handleSaveReplyToKnowledge(msg)}
                              className="inline-flex items-center gap-1 rounded-md border border-slate-200 bg-white px-2 py-0.5 text-[10.5px] text-slate-600 transition hover:border-indigo-300 hover:text-indigo-700"
                            >
                              <BookOpen size={11} /> 存入知识库
                            </button>
                          </div>
                        ) : null}
                      </div>
                    </div>
                  ),
                )
              )}
              <div ref={chatEndRef} />
            </div>
          </div>
        ) : (
          <div className="flex-1 flex flex-col justify-center px-5 py-4 text-xs text-slate-500">
            <div className="rounded-2xl border border-slate-200 bg-slate-50/70 p-4 space-y-2.5">
              <p className="font-medium text-slate-800">随手记待办模式</p>
              <p className="text-[11.5px] leading-relaxed text-slate-500">
                在下方输入内容、粘贴截图或附件，点击「保存待办」后将直接写入任务列表（不自动执行）。第一行自动作为待办标题。
              </p>
              <div className="flex items-center gap-2 pt-1">
                <span className="text-[11px] font-medium text-slate-600">优先级：</span>
                {[
                  { value: 0, label: "普通" },
                  { value: 1, label: "高优" },
                  { value: 2, label: "紧急" },
                ].map((p) => (
                  <button
                    key={p.value}
                    type="button"
                    onClick={() => setPriority(p.value)}
                    className={cn(
                      "rounded-lg border px-2.5 py-0.5 text-[11px] font-medium transition",
                      priority === p.value
                        ? "border-indigo-500 bg-indigo-50 text-indigo-700"
                        : "border-slate-200 bg-white text-slate-600 hover:border-slate-300",
                    )}
                  >
                    {p.label}
                  </button>
                ))}
              </div>
            </div>
          </div>
        )}

        {/* Toast 反馈条 */}
        {toast ? (
          <div
            className={cn(
              "mx-4 mb-1.5 flex items-center justify-between gap-2 rounded-xl border px-3 py-1.5 text-[11px]",
              toast.tone === "error"
                ? "border-rose-200 bg-rose-50 text-rose-700"
                : toast.tone === "success"
                  ? "border-emerald-200 bg-emerald-50 text-emerald-700"
                  : "border-indigo-200 bg-indigo-50 text-indigo-700",
            )}
          >
            <span className="inline-flex items-center gap-1.5 truncate">
              <CheckCircle2 size={12} />
              {toast.text}
            </span>
            <div className="flex shrink-0 items-center gap-1.5">
              {toast.taskId ? (
                <button
                  type="button"
                  onClick={() => {
                    void api.focusMainWindow("tasks", toast.taskId ?? null, null);
                    void api.hideQuickCapture();
                  }}
                  className="inline-flex items-center gap-1 rounded-md bg-emerald-600 px-2 py-0.5 text-[10.5px] font-medium text-white hover:bg-emerald-700"
                >
                  去主窗口查看 <ExternalLink size={10} />
                </button>
              ) : null}
              <button
                type="button"
                onClick={() => setToast(null)}
                className="opacity-60 hover:opacity-100"
              >
                <X size={12} />
              </button>
            </div>
          </div>
        ) : null}

        {/* 底部控制与可拖拽输入区 */}
        <div className="shrink-0 border-t border-slate-200/80 bg-slate-50/75 px-4 pb-3 pt-1">
          {/* 拖拽调节输入框高低手柄 */}
          <div
            onMouseDown={startResizeInput}
            onDoubleClick={() => {
              setInputHeight(78);
              window.localStorage.setItem("ws.quick.inputHeight", "78");
            }}
            title="上下拖拽调整输入框高度（双击恢复默认）"
            className="group mb-1 flex h-2.5 cursor-ns-resize items-center justify-center"
          >
            <span className="h-1 w-10 rounded-full bg-slate-200 transition group-hover:bg-indigo-400" />
          </div>

          {/* AI 引擎 / 数字员工选择栏（对话模式） */}
          {panelMode === "chat" ? (
            <div className="mb-2 flex flex-wrap items-center gap-1.5">
              <div className="inline-flex items-center rounded-lg bg-slate-200/70 p-0.5 text-[10.5px]">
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
                  <Bot size={10} /> 数字员工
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
                    const meta = toolBadgeMeta(tool);
                    const BadgeIcon = meta.icon;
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
                        <BadgeIcon size={11} />
                        <span>{tool.name}</span>
                        <span
                          className={cn(
                            "rounded px-1 text-[9px] border",
                            active
                              ? "border-white/30 bg-white/15 text-white"
                              : meta.color,
                          )}
                        >
                          {meta.label}
                        </span>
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
                      <span
                        className="inline-block h-1.5 w-1.5 rounded-full"
                        style={{
                          backgroundColor: active
                            ? "#ffffff"
                            : emp.avatarColor || "#6366f1",
                        }}
                      />
                      @{emp.name}
                    </button>
                  );
                })
              )}
            </div>
          ) : null}

          {/* 已附加的图片/文件预览 */}
          {attachments.length > 0 ? (
            <div className="mb-2 flex flex-wrap items-center gap-1.5 max-h-24 overflow-y-auto">
              {attachments.map((att) =>
                att.kind === "image" && att.previewUrl ? (
                  <div
                    key={att.id}
                    className="relative h-12 w-14 overflow-hidden rounded-lg border border-slate-200 bg-white shadow-sm"
                  >
                    <img
                      src={att.previewUrl}
                      alt={att.name}
                      className="h-full w-full object-cover"
                    />
                    <button
                      type="button"
                      onClick={() =>
                        setAttachments((prev) => prev.filter((x) => x.id !== att.id))
                      }
                      className="absolute right-0.5 top-0.5 flex h-4 w-4 items-center justify-center rounded-full bg-slate-900/75 text-white hover:bg-rose-600"
                    >
                      <X size={9} />
                    </button>
                  </div>
                ) : (
                  <span
                    key={att.id}
                    className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-white px-2 py-1 text-[11px] text-slate-700"
                  >
                    <FileText size={12} className="text-indigo-500" />
                    <span className="max-w-[130px] truncate">{att.name}</span>
                    {att.size ? (
                      <span className="text-[9.5px] text-slate-400">
                        {formatBytes(att.size)}
                      </span>
                    ) : null}
                    <button
                      type="button"
                      onClick={() =>
                        setAttachments((prev) => prev.filter((x) => x.id !== att.id))
                      }
                      className="text-slate-400 hover:text-rose-600"
                    >
                      <X size={11} />
                    </button>
                  </span>
                ),
              )}
            </div>
          ) : null}

          {saved.status && <p role="status" className="mb-1 text-xs text-slate-500">{saved.status}</p>}
          {/* 输入框 */}
          <div className="rounded-xl border border-slate-200 bg-white p-2 focus-within:border-indigo-400 focus-within:ring-2 focus-within:ring-indigo-100 select-text">
            <textarea
              ref={textareaRef}
              autoFocus
              value={content}
              readOnly={!bootstrap || (!!activeRequestId && !activeSessionId) || savingTodo}
              onChange={(e) => setContent(e.target.value)}
              onPaste={(e) => void handlePaste(e)}
              onKeyDown={handleTextareaKeyDown}
              style={{ height: `${inputHeight}px` }}
              placeholder={
                panelMode === "chat"
                  ? `直接向 ${currentEngineLabel} 提问…（⌘/Ctrl+V 粘贴截图/文件，⌘/Ctrl+Enter 发送）`
                  : "随手记待办，第一行作为标题…（支持粘贴截图或附件，⌘/Ctrl+Enter 保存）"
              }
              className="w-full resize-none overflow-y-auto bg-transparent text-xs leading-relaxed text-slate-800 placeholder:text-slate-400 outline-none"
            />

            <div className="mt-1.5 flex flex-wrap items-center justify-between gap-2 border-t border-slate-100 pt-1.5">
              <div className="flex flex-wrap items-center gap-1.5">
                {panelMode === "chat" ? (
                  <button
                    type="button"
                    onClick={() => void handleToggleWorkspaceMcp()}
                    className={cn(
                      "inline-flex items-center gap-1 rounded-lg border px-2 py-1 text-[11px] font-medium transition",
                      enableWorkspaceMcp
                        ? "border-emerald-300 bg-emerald-50 text-emerald-700"
                        : "border-slate-200 bg-slate-50 text-slate-500 hover:border-slate-300",
                    )}
                    title={
                      enableWorkspaceMcp
                        ? "已开启：按需接入本地知识库、会议纪要与项目 MCP 工具"
                        : "已关闭：纯模型对话，不检索本地知识库/会议纪要或调用 MCP"
                    }
                  >
                    <Database size={11} />
                    <span>知识库 &amp; MCP</span>
                  </button>
                ) : null}
                <button
                  type="button"
                  onClick={() => void pickLocalFiles()}
                  className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-slate-50 px-2 py-1 text-[11px] font-medium text-slate-600 transition hover:border-indigo-300 hover:text-indigo-700"
                >
                  <ImagePlus size={12} /> 图片 / 附件
                </button>
                <button
                  type="button"
                  onClick={() => void pickWorkDir()}
                  className={cn(
                    "inline-flex items-center gap-1 rounded-lg border px-2 py-1 text-[11px] transition",
                    workDir
                      ? "border-indigo-200 bg-indigo-50 text-indigo-700"
                      : "border-slate-200 bg-slate-50 text-slate-600 hover:border-slate-300",
                  )}
                  title={workDir || "可选：绑定代码或资料目录"}
                >
                  <FolderOpen size={12} />
                  <span className="max-w-[110px] truncate">
                    {workDir ? workDir.split(/[\\/]/).pop() : "目录"}
                  </span>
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

              {panelMode === "chat" ? (
                activeRequestId ? (
                  <button
                    type="button"
                    onClick={() => void handleAbort()}
                    className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3 py-1 text-[11.5px] font-medium text-white shadow-sm hover:bg-rose-700"
                  >
                    <Square size={11} /> 停止生成
                  </button>
                ) : (
                  <button
                    type="button"
                    onClick={() => void handleAskDirect()}
                    className="inline-flex items-center gap-1.5 rounded-lg bg-gradient-to-r from-indigo-600 to-violet-600 px-3.5 py-1 text-[11.5px] font-medium text-white shadow-sm hover:from-indigo-500 hover:to-violet-500"
                  >
                    <Send size={12} /> 问 {currentEngineLabel}
                  </button>
                )
              ) : (
                <button
                  type="button"
                  disabled={savingTodo}
                  onClick={() => void handleSaveTodoOnly()}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-1 text-[11.5px] font-medium text-white shadow-sm hover:bg-indigo-700 disabled:opacity-50"
                >
                  {savingTodo ? (
                    <Loader2 size={12} className="animate-spin" />
                  ) : (
                    <ClipboardCheck size={12} />
                  )}
                  保存待办
                </button>
              )}
            </div>
          </div>
        </div>

        {dragging ? (
          <div className="pointer-events-none absolute inset-3 z-40 flex items-center justify-center rounded-xl border-2 border-dashed border-indigo-400 bg-indigo-50/90 text-xs font-medium text-indigo-700 backdrop-blur-sm">
            松开鼠标即可附加图片或文件
          </div>
        ) : null}
      </div>
    </div>
  );
}
