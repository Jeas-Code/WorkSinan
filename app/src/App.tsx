import { useCallback, useEffect, useState } from "react";
import {
  Activity,
  BarChart3,
  BookOpen,
  Bot,
  CalendarDays,
  CheckCircle2,
  Info,
  LayoutDashboard,
  Loader2,
  MessageSquare,
  Settings2,
  XCircle,
} from "lucide-react";
import { api } from "./lib/api";
import { useTauriEvent } from "./lib/useTauriEvent";
import type { Bootstrap, McpStatus, ThemeMode, ToastTone } from "./lib/types";
import { cn, errText } from "./lib/utils";
import { ConfirmProvider } from "./components/ConfirmProvider";
import { ErrorBoundary } from "./components/ErrorBoundary";
import TasksView from "./views/TasksView";
import BoardView from "./views/BoardView";
import ChatGroupsView from "./views/ChatGroupsView";
import EmployeesView from "./views/EmployeesView";
import KnowledgeView from "./views/KnowledgeView";
import MeetingsView from "./views/MeetingsView";
import MonitorView from "./views/MonitorView";
import SettingsView from "./views/SettingsView";

type ViewKey =
  | "tasks"
  | "board"
  | "chat"
  | "employees"
  | "knowledge"
  | "meetings"
  | "monitor"
  | "settings";

interface Toast {
  id: number;
  message: string;
  tone: ToastTone;
}

const NAV_ITEMS: Array<{
  key: ViewKey;
  label: string;
  icon: typeof LayoutDashboard;
}> = [
  { key: "tasks", label: "任务工作台", icon: LayoutDashboard },
  { key: "board", label: "任务看板", icon: BarChart3 },
  { key: "chat", label: "聊天群组", icon: MessageSquare },
  { key: "employees", label: "数字员工", icon: Bot },
  { key: "knowledge", label: "知识库", icon: BookOpen },
  { key: "meetings", label: "会议中心", icon: CalendarDays },
  { key: "monitor", label: "额度与工具监控", icon: Activity },
  { key: "settings", label: "系统设置", icon: Settings2 },
];

function ToastIcon({ tone }: { tone: ToastTone }) {
  if (tone === "success") return <CheckCircle2 size={16} className="text-emerald-500" />;
  if (tone === "error") return <XCircle size={16} className="text-rose-500" />;
  return <Info size={16} className="text-indigo-500" />;
}

function applyTheme(mode: ThemeMode) {
  const prefersDark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  const dark = mode === "dark" || (mode === "system" && prefersDark);
  document.documentElement.classList.toggle("dark", dark);
}

function readTheme(): ThemeMode {
  const saved = localStorage.getItem("worksinan.theme");
  return saved === "light" || saved === "dark" ? saved : "system";
}

export default function App() {
  const [view, setView] = useState<ViewKey>("tasks");
  const [bootstrap, setBootstrap] = useState<Bootstrap | null>(null);
  const [loadError, setLoadError] = useState("");
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [theme, setTheme] = useState<ThemeMode>(readTheme);

  useEffect(() => {
    applyTheme(theme);
    localStorage.setItem("worksinan.theme", theme);
    if (theme !== "system") return;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const handler = () => applyTheme("system");
    media.addEventListener("change", handler);
    return () => media.removeEventListener("change", handler);
  }, [theme]);

  const notify = useCallback((message: string, tone: ToastTone = "info") => {
    const id = Date.now() + Math.random();
    setToasts((prev) => [...prev, { id, message, tone }]);
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 4200);
  }, []);

  const refreshBootstrap = useCallback(async () => {
    try {
      const data = await api.getBootstrap();
      setBootstrap(data);
      setLoadError("");
    } catch (error) {
      setLoadError(errText(error));
    }
  }, []);

  useEffect(() => {
    void refreshBootstrap();
  }, [refreshBootstrap]);

  useTauriEvent<McpStatus>("mcp-status-changed", (payload) => {
    setBootstrap((prev) => (prev ? { ...prev, mcpStatus: payload } : prev));
  });
  useTauriEvent("workspace-changed", () => {
    void refreshBootstrap();
  });
  useTauriEvent<{ title: string }>("meeting-added", (payload) => {
    notify(`新会议文档已入库：${payload.title}`, "success");
  });

  if (loadError) {
    return (
      <div className="flex h-full items-center justify-center bg-slate-50 p-8">
        <div className="max-w-lg rounded-2xl border border-rose-200 bg-white p-8 text-center shadow-card">
          <XCircle className="mx-auto mb-3 text-rose-500" size={36} />
          <h1 className="text-lg font-semibold text-slate-900">WorkSinan 初始化失败</h1>
          <p className="mt-2 text-sm leading-6 text-slate-500">{loadError}</p>
          <button
            onClick={() => void refreshBootstrap()}
            className="mt-5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white hover:bg-indigo-500"
          >
            重试
          </button>
        </div>
      </div>
    );
  }

  if (!bootstrap) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 bg-slate-950 text-slate-300">
        <Loader2 className="animate-spin" size={28} />
        <p className="text-xs tracking-wide text-slate-400">正在启动 WorkSinan · 司南…</p>
      </div>
    );
  }

  const mcpRunning = bootstrap.mcpStatus.running;

  return (
    <ConfirmProvider>
    <div className="flex h-full bg-slate-50 text-slate-800">
      <aside className="flex w-60 shrink-0 flex-col bg-ink-950 text-slate-300">
        <div className="flex items-center gap-3 px-5 pb-5 pt-6">
          <img
            src="/app-icon.png"
            alt="WorkSinan"
            className="h-9 w-9 shrink-0 rounded-xl shadow-lg shadow-indigo-900/40"
          />
          <div>
            <p className="text-sm font-semibold text-white">WorkSinan</p>
            <p className="text-[11px] text-slate-500">司南 · 本地 AI 工作指南针</p>
          </div>
        </div>

        <nav className="flex-1 space-y-1 px-3">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const active = view === item.key;
            return (
              <button
                key={item.key}
                onClick={() => setView(item.key)}
                className={cn(
                  "flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-[13px] transition",
                  active
                    ? "bg-white/10 font-medium text-white shadow-inner"
                    : "text-slate-400 hover:bg-white/5 hover:text-slate-200",
                )}
              >
                <Icon size={17} strokeWidth={1.9} />
                {item.label}
              </button>
            );
          })}
        </nav>

        <div className="space-y-2.5 border-t border-white/10 px-5 py-4 text-[11px] text-slate-500">
          <div className="flex items-center justify-between">
            <span>主动巡检</span>
            <span className="flex items-center gap-1.5">
              <span
                className={cn(
                  "h-1.5 w-1.5 rounded-full",
                  bootstrap.scheduler.enabled ? "bg-emerald-400" : "bg-slate-500",
                )}
              />
              {bootstrap.scheduler.enabled
                ? `运行中 · ${bootstrap.scheduler.intervalSeconds}s`
                : "已关闭"}
            </span>
          </div>
          <div className="flex items-center justify-between">
            <span>MCP Server</span>
            <span className="flex items-center gap-1.5">
              <span
                className={cn(
                  "h-1.5 w-1.5 rounded-full",
                  mcpRunning ? "bg-emerald-400" : "bg-rose-400",
                )}
              />
              {mcpRunning ? `:${bootstrap.mcp.port}` : "未运行"}
            </span>
          </div>
          <div className="flex items-center justify-between">
            <span>版本</span>
            <span className="font-mono text-slate-400">v{bootstrap.appVersion}</span>
          </div>
          <p className="truncate pt-1 text-[10px] text-slate-600" title={bootstrap.workspaceRoot}>
            {bootstrap.workspaceRoot}
          </p>
        </div>
      </aside>

      <main className="min-w-0 flex-1">
        <ErrorBoundary
          key={view}
          scope={NAV_ITEMS.find((item) => item.key === view)?.label}
        >
          {view === "tasks" && (
            <TasksView
              bootstrap={bootstrap}
              refreshBootstrap={refreshBootstrap}
              notify={notify}
            />
          )}
          {view === "board" && (
            <BoardView bootstrap={bootstrap} notify={notify} />
          )}
          {view === "chat" && (
            <ChatGroupsView
              notify={notify}
              onNavigateToTasks={() => setView("tasks")}
            />
          )}
          {view === "employees" && (
            <EmployeesView bootstrap={bootstrap} notify={notify} />
          )}
          {view === "knowledge" && (
            <KnowledgeView bootstrap={bootstrap} notify={notify} />
          )}
          {view === "meetings" && (
            <MeetingsView bootstrap={bootstrap} notify={notify} />
          )}
          {view === "monitor" && (
            <MonitorView bootstrap={bootstrap} notify={notify} />
          )}
          {view === "settings" && (
            <SettingsView
              bootstrap={bootstrap}
              refreshBootstrap={refreshBootstrap}
              notify={notify}
              theme={theme}
              onThemeChange={setTheme}
            />
          )}
        </ErrorBoundary>
      </main>

      <div className="pointer-events-none fixed bottom-5 right-5 z-[60] flex w-80 flex-col gap-2">
        {toasts.map((toast) => (
          <div
            key={toast.id}
            className="pointer-events-auto flex items-start gap-2.5 rounded-xl border border-slate-200 bg-white px-4 py-3 text-xs text-slate-700 shadow-xl"
          >
            <div className="mt-0.5">
              <ToastIcon tone={toast.tone} />
            </div>
            <p className="flex-1 leading-5">{toast.message}</p>
          </div>
        ))}
      </div>
    </div>
    </ConfirmProvider>
  );
}
