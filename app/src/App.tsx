import { lazy, Suspense, useCallback, useEffect, useMemo, useState } from "react";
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
  Palette,
  Settings2,
  Sparkles,
  Target,
  XCircle,
} from "lucide-react";
import { api } from "./lib/api";
import { useTauriEvent } from "./lib/useTauriEvent";
import type {
  AppearanceConfig,
  AppUpdateCheck,
  Bootstrap,
  ChatMessage,
  McpStatus,
  ThemeSkin,
  ToastTone,
} from "./lib/types";
import {
  clearGroupUnread,
  formatUnreadBadge,
  getTotalUnreadCount,
  pruneDeletedGroups,
  readUnreadMap,
  recordUnreadMessage,
  removeUnreadMessage,
  saveUnreadMap,
} from "./lib/chatUnread";
import type { ChatUnreadMap } from "./lib/chatUnread";
import {
  applyAppearanceToDocument,
  getSkinMeta,
  readAppearance,
  saveAppearance,
} from "./lib/theme";
import {
  clearCustomWallpaper,
  loadCustomWallpaper,
  saveCustomWallpaper,
} from "./lib/wallpaperDb";
import { cn, errText } from "./lib/utils";
import { clearAllDocCaches, invalidateDocCache } from "./lib/docCache";
import { ConfirmProvider } from "./components/ConfirmProvider";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { ThemeQuickModal } from "./components/ThemeQuickModal";
import { SidebarSkinAccent, ThemeBackdropDecor } from "./components/ThemeBackdropDecor";
import TasksView from "./views/TasksView";

// 非首屏主视图按需懒加载，减小首屏 JS 体积
const BoardView = lazy(() => import("./views/BoardView"));
const GoalsView = lazy(() => import("./views/GoalsView"));
const ChatGroupsView = lazy(() => import("./views/ChatGroupsView"));
const EmployeesView = lazy(() => import("./views/EmployeesView"));
const KnowledgeView = lazy(() => import("./views/KnowledgeView"));
const MeetingsView = lazy(() => import("./views/MeetingsView"));
const MonitorView = lazy(() => import("./views/MonitorView"));
const SettingsView = lazy(() => import("./views/SettingsView"));

type ViewKey =
  | "tasks"
  | "board"
  | "goals"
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
  { key: "goals", label: "长期目标", icon: Target },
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

export default function App() {
  const [view, setView] = useState<ViewKey>("tasks");
  const [pendingTaskId, setPendingTaskId] = useState<string | null>(null);
  const [pendingPrivateSessionId, setPendingPrivateSessionId] = useState<string | null>(null);
  const [activeChatGroupId, setActiveChatGroupId] = useState<string | null>(null);
  const [chatUnreadMap, setChatUnreadMap] = useState<ChatUnreadMap>(readUnreadMap);
  const [bootstrap, setBootstrap] = useState<Bootstrap | null>(null);
  const [loadError, setLoadError] = useState("");
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [appearance, setAppearance] = useState<AppearanceConfig>(readAppearance);
  const [wallpaperUrl, setWallpaperUrl] = useState<string | null>(null);
  const [showThemeModal, setShowThemeModal] = useState(false);
  const [availableUpdate, setAvailableUpdate] = useState<AppUpdateCheck | null>(null);
  const [autoCheckDone, setAutoCheckDone] = useState(false);

  // 应用主题皮肤与毛玻璃参数，同步到后端供 MCP 查询，并在跟随系统时监听系统明暗变化
  useEffect(() => {
    applyAppearanceToDocument(appearance);
    saveAppearance(appearance);
    void api.syncAppAppearance(appearance).catch((err) => {
      // 同步失败会让 MCP get_app_appearance 读到过期外观，需可排查而非静默丢弃
      console.warn("[WorkSinan] 外观配置同步到后端失败", err);
    });
    if (appearance.mode !== "system") return;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const handler = () => applyAppearanceToDocument(appearance);
    media.addEventListener("change", handler);
    return () => media.removeEventListener("change", handler);
  }, [appearance]);

  // 启动时从 IndexedDB 恢复自定义背景图
  useEffect(() => {
    let active = true;
    loadCustomWallpaper()
      .then((url) => {
        if (!active) return;
        if (url) {
          setWallpaperUrl(url);
          setAppearance((prev) => (prev.hasWallpaper ? prev : { ...prev, hasWallpaper: true }));
        } else {
          setAppearance((prev) => (prev.hasWallpaper ? { ...prev, hasWallpaper: false } : prev));
        }
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);

  const updateAppearance = useCallback((patch: Partial<AppearanceConfig>) => {
    setAppearance((prev) => ({ ...prev, ...patch }));
  }, []);

  const selectSkin = useCallback((skin: ThemeSkin) => {
    const meta = getSkinMeta(skin);
    setAppearance((prev) => ({
      ...prev,
      skin,
      mode: meta.defaultMode,
    }));
  }, []);

  const uploadWallpaper = useCallback(async (dataUrl: string) => {
    await saveCustomWallpaper(dataUrl);
    setWallpaperUrl(dataUrl);
    setAppearance((prev) => ({ ...prev, hasWallpaper: true }));
  }, []);

  const clearWallpaper = useCallback(async () => {
    await clearCustomWallpaper();
    setWallpaperUrl(null);
    setAppearance((prev) => ({ ...prev, hasWallpaper: false }));
  }, []);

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
    clearAllDocCaches();
    void refreshBootstrap();
  });
  useTauriEvent<{ docType?: string }>("documents-changed", (payload) => {
    invalidateDocCache(payload?.docType);
  });
  useTauriEvent<{ title: string }>("meeting-added", (payload) => {
    invalidateDocCache("meeting");
    notify(`新会议文档已入库：${payload.title}`, "success");
  });
  useTauriEvent<{
    appearance?: Partial<AppearanceConfig>;
    clearWallpaper?: boolean;
    skinName?: string;
  }>("appearance-updated", (payload) => {
    if (payload?.clearWallpaper) {
      void clearCustomWallpaper().catch(() => undefined);
      setWallpaperUrl(null);
    }
    if (payload?.appearance) {
      setAppearance((prev) => ({
        ...prev,
        ...payload.appearance,
        hasWallpaper: payload.clearWallpaper
          ? false
          : (payload.appearance?.hasWallpaper ?? prev.hasWallpaper),
      }));
    } else if (payload?.clearWallpaper) {
      setAppearance((prev) => ({ ...prev, hasWallpaper: false }));
    }
    const label = payload?.skinName
      ? payload.clearWallpaper
        ? `已切换至「${payload.skinName}」主题并清除背景图`
        : `已切换至「${payload.skinName}」主题`
      : payload?.clearWallpaper
        ? "已清除自定义背景图"
        : "外观主题已更新";
    notify(label, "success");
  });
  useTauriEvent<{
    tab?: string | null;
    taskId?: string | null;
    sessionId?: string | null;
  }>("navigate-main", (payload) => {
    const allowed = [
      "tasks",
      "board",
      "chat",
      "employees",
      "knowledge",
      "meetings",
      "monitor",
      "settings",
    ] as const;
    if (payload?.taskId) {
      setPendingTaskId(payload.taskId);
    }
    if (payload?.sessionId) {
      setPendingPrivateSessionId(payload.sessionId);
    }
    if (
      payload?.tab &&
      (allowed as readonly string[]).includes(payload.tab)
    ) {
      setView(payload.tab as (typeof allowed)[number]);
    }
  });

  // 启动自动检查更新闭环：仅在用户开启 autoCheck 且已配置更新源与公钥时静默执行一次
  useEffect(() => {
    if (autoCheckDone || !bootstrap) return;
    const u = bootstrap.updater;
    if (!u?.autoCheck || !u.endpoint || !u.pubkey) return;
    setAutoCheckDone(true);
    api
      .checkAppUpdate()
      .then((res) => {
        if (res.available) {
          setAvailableUpdate(res);
        }
      })
      .catch(() => undefined);
  }, [autoCheckDone, bootstrap]);

  // 持久化群聊未读红点，并在切入当前群组时自动清零
  useEffect(() => {
    saveUnreadMap(chatUnreadMap);
  }, [chatUnreadMap]);

  useEffect(() => {
    if (view === "chat" && activeChatGroupId) {
      setChatUnreadMap((prev) => clearGroupUnread(prev, activeChatGroupId));
    }
  }, [view, activeChatGroupId]);

  useTauriEvent<ChatMessage>("chat-message-created", (msg) => {
    setChatUnreadMap((prev) =>
      recordUnreadMessage(prev, msg, {
        isViewingChat: view === "chat",
        activeGroupId: activeChatGroupId,
      }),
    );
  });
  useTauriEvent<ChatMessage>("chat-message-updated", (msg) => {
    setChatUnreadMap((prev) =>
      recordUnreadMessage(prev, msg, {
        isViewingChat: view === "chat",
        activeGroupId: activeChatGroupId,
      }),
    );
  });
  useTauriEvent<{ groupId: string; messageId: string }>("chat-message-deleted", (payload) => {
    setChatUnreadMap((prev) => removeUnreadMessage(prev, payload.groupId, payload.messageId));
  });
  useTauriEvent<{ groupId: string }>("chat-messages-cleared", (payload) => {
    setChatUnreadMap((prev) => clearGroupUnread(prev, payload.groupId));
  });

  const handleChatGroupsLoaded = useCallback((groupIds: string[]) => {
    setChatUnreadMap((prev) => pruneDeletedGroups(prev, groupIds));
  }, []);

  const totalChatUnread = useMemo(() => getTotalUnreadCount(chatUnreadMap), [chatUnreadMap]);

  const currentSkinMeta = getSkinMeta(appearance.skin);

  if (loadError) {
    return (
      <div className="relative flex h-full items-center justify-center p-8">
        <div className="ws-backdrop-canvas fixed inset-0 -z-10" />
        <div className="ws-glass-card max-w-lg rounded-xl border border-rose-200 bg-white p-8 text-center shadow-float">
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
      <div className="relative flex h-full flex-col items-center justify-center gap-3 text-slate-600 dark:text-slate-300">
        <div className="ws-backdrop-canvas fixed inset-0 -z-10" />
        <Loader2 className="animate-spin text-indigo-500" size={28} />
        <p className="text-xs tracking-wide opacity-80">正在启动 WorkSinan · 司南…</p>
      </div>
    );
  }

  const mcpRunning = bootstrap.mcpStatus.running;

  return (
    <ConfirmProvider>
      <div className="relative flex h-full overflow-hidden text-slate-800">
        {/* 全局氛围主题背景层 + 主题元素矢量点缀 + 用户自定义壁纸层 */}
        <div className="ws-backdrop-canvas pointer-events-none fixed inset-0 -z-30" />
        {!wallpaperUrl ? <ThemeBackdropDecor skin={appearance.skin} /> : null}
        {wallpaperUrl ? (
          <>
            <div
              className="ws-backdrop-image pointer-events-none fixed inset-0 -z-20 bg-cover bg-center"
              style={{ backgroundImage: `url(${wallpaperUrl})` }}
            />
            <div className="ws-backdrop-scrim pointer-events-none fixed inset-0 -z-10" />
          </>
        ) : null}

        {/* 与 macOS 窗口圆角统一的浮动毛玻璃侧边栏 */}
        <aside className="ws-sidebar relative m-2.5 mr-0 flex w-64 shrink-0 flex-col overflow-hidden rounded-xl transition-all duration-300">
          <SidebarSkinAccent skin={appearance.skin} />
          <div className="flex items-center gap-3 px-4 pb-4 pt-5">
            <img
              src="/app-icon.png"
              alt="WorkSinan"
              className="h-9 w-9 shrink-0 rounded-[10px] shadow-lg ring-1 ring-white/25"
            />
            <div className="min-w-0">
              <p className="truncate text-sm font-semibold tracking-tight text-white">
                WorkSinan
              </p>
              <p
                className="truncate text-[11px]"
                style={{ color: "var(--ws-sidebar-muted)" }}
              >
                司南 · 本地 AI 工作指南针
              </p>
            </div>
          </div>

          <nav className="flex-1 space-y-1 overflow-y-auto px-2.5">
            {NAV_ITEMS.map((item) => {
              const Icon = item.icon;
              const active = view === item.key;
              return (
                <button
                  key={item.key}
                  onClick={() => setView(item.key)}
                  className={cn(
                    "flex w-full items-center gap-3 rounded-[10px] px-3 py-2 text-[13px] transition-all duration-200 active:scale-[0.98]",
                    active
                      ? "ws-sidebar-nav-active font-medium"
                      : "ws-sidebar-nav-idle",
                  )}
                >
                  <Icon size={17} strokeWidth={active ? 2.1 : 1.85} />
                  <span className="truncate">{item.label}</span>
                  {item.key === "chat" && totalChatUnread > 0 ? (
                    <span
                      className="ml-auto inline-flex h-[18px] min-w-[18px] shrink-0 items-center justify-center rounded-full bg-[#FA5151] px-1.5 text-[10px] font-semibold leading-none text-white shadow-sm ring-2 ring-white/20"
                      title={`${totalChatUnread} 条数字员工新回复`}
                      aria-label={`${totalChatUnread} 条未读消息`}
                    >
                      {formatUnreadBadge(totalChatUnread)}
                    </span>
                  ) : null}
                </button>
              );
            })}
          </nav>

          {/* 悬浮快记助手与主题皮肤快捷入口 */}
          <div className="space-y-1.5 px-2.5 pb-2 pt-2">
            <button
              type="button"
              onClick={() =>
                api
                  .toggleQuickCapture()
                  .catch((error) => notify(errText(error), "error"))
              }
              className="ws-sidebar-nav-idle flex w-full items-center justify-between gap-2 rounded-[10px] px-3 py-2 text-left text-xs transition"
              title="呼出或隐藏全局悬浮快记助手"
            >
              <span className="flex min-w-0 items-center gap-2">
                <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-lg bg-gradient-to-br from-indigo-500 to-violet-500 text-white shadow-sm ring-1 ring-white/30">
                  <Sparkles size={12} />
                </span>
                <span className="truncate font-medium text-white/95">
                  悬浮助手
                </span>
              </span>
              <span
                className="shrink-0 rounded-md px-1.5 py-0.5 font-mono text-[9.5px]"
                style={{
                  background: "var(--ws-sidebar-hover-bg)",
                  color: "var(--ws-sidebar-muted)",
                }}
              >
                {(bootstrap.quickCapture?.shortcut || "⌘⇧Space")
                  .replace("CommandOrControl", "⌘")
                  .replace(/\+/g, "")}
              </span>
            </button>
            <button
              type="button"
              onClick={() => setShowThemeModal(true)}
              className="ws-sidebar-nav-idle flex w-full items-center justify-between gap-2 rounded-[10px] px-3 py-2 text-left text-xs transition"
              title="切换主题皮肤或自定义背景图"
            >
              <span className="flex min-w-0 items-center gap-2">
                <span
                  className="flex h-6 w-6 shrink-0 items-center justify-center rounded-lg shadow-sm ring-1 ring-white/30"
                  style={{ background: currentSkinMeta.preview.canvas }}
                >
                  <Palette
                    size={12}
                    style={{ color: currentSkinMeta.preview.accent }}
                  />
                </span>
                <span className="truncate font-medium text-white/95">
                  {currentSkinMeta.name}主题
                </span>
              </span>
              <span
                className="shrink-0 rounded-md px-2 py-0.5 text-[10px]"
                style={{
                  background: "var(--ws-sidebar-hover-bg)",
                  color: "var(--ws-sidebar-muted)",
                }}
              >
                {wallpaperUrl ? "自定义壁纸" : "换肤"}
              </span>
            </button>
          </div>

          <div
            className="space-y-2 border-t px-5 py-4 text-[11px]"
            style={{
              borderColor: "var(--ws-sidebar-divider)",
              color: "var(--ws-sidebar-muted)",
            }}
          >
            <div className="flex items-center justify-between">
              <span>主动巡检</span>
              <span className="flex items-center gap-1.5">
                <span
                  className={cn(
                    "h-1.5 w-1.5 rounded-full",
                    bootstrap.scheduler.enabled ? "bg-emerald-400" : "bg-white/40",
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
              <span className="font-mono text-white/80">v{bootstrap.appVersion}</span>
            </div>
            <p
              className="truncate pt-0.5 text-[10px]"
              style={{ color: "var(--ws-sidebar-subtle)" }}
              title={bootstrap.workspaceRoot}
            >
              {bootstrap.workspaceRoot}
            </p>
          </div>
        </aside>

        {/* 与 macOS 窗口圆角统一的浮动毛玻璃主舞台 */}
        <main className="ws-main-stage m-2.5 flex min-w-0 flex-1 flex-col overflow-hidden rounded-xl transition-all duration-300">
          {availableUpdate?.available ? (
            <div className="flex shrink-0 items-center justify-between gap-3 border-b border-emerald-200 bg-emerald-50/95 px-5 py-2 text-xs text-emerald-900">
              <span>
                发现新版本 <strong>v{availableUpdate.version}</strong>（当前 v{availableUpdate.currentVersion}），可一键验签升级。
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => {
                    setView("settings");
                    setAvailableUpdate(null);
                  }}
                  className="rounded-lg bg-emerald-600 px-2.5 py-1 text-[11px] font-medium text-white hover:bg-emerald-700"
                >
                  前往升级
                </button>
                <button
                  type="button"
                  onClick={() => setAvailableUpdate(null)}
                  className="rounded-lg px-2 py-1 text-[11px] text-emerald-700 hover:bg-emerald-100"
                >
                  稍后
                </button>
              </div>
            </div>
          ) : null}
          <div className="min-h-0 flex-1">
          <ErrorBoundary
            key={view}
            scope={NAV_ITEMS.find((item) => item.key === view)?.label}
          >
            <Suspense
              fallback={
                <div className="flex h-full items-center justify-center text-slate-400">
                  <Loader2 className="animate-spin" size={22} />
                </div>
              }
            >
              {view === "tasks" && (
                <TasksView
                  bootstrap={bootstrap}
                  refreshBootstrap={refreshBootstrap}
                  notify={notify}
                  initialTaskId={pendingTaskId}
                  onConsumeInitialTaskId={() => setPendingTaskId(null)}
                  onOpenGoals={() => setView("goals")}
                  onOpenGroup={(groupId) => {
                    setActiveChatGroupId(groupId);
                    setView("chat");
                  }}
                />
              )}
              {view === "board" && (
                <BoardView bootstrap={bootstrap} notify={notify} />
              )}
              {view === "goals" && (
                <GoalsView
                  notify={notify}
                  onOpenGroup={(groupId) => {
                    setActiveChatGroupId(groupId);
                    setView("chat");
                  }}
                />
              )}
              {view === "chat" && (
                <ChatGroupsView
                  notify={notify}
                  activeGroupId={activeChatGroupId}
                  onActiveGroupChange={setActiveChatGroupId}
                  unreadMap={chatUnreadMap}
                  onGroupsLoaded={handleChatGroupsLoaded}
                  initialPrivateSessionId={pendingPrivateSessionId}
                  onConsumeInitialPrivateSessionId={() => setPendingPrivateSessionId(null)}
                  onNavigateToTasks={(taskId?: string) => {
                    setPendingTaskId(taskId ?? null);
                    setView("tasks");
                  }}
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
                  appearance={appearance}
                  wallpaperUrl={wallpaperUrl}
                  onChangeAppearance={updateAppearance}
                  onSelectSkin={selectSkin}
                  onUploadWallpaper={uploadWallpaper}
                  onClearWallpaper={clearWallpaper}
                />
              )}
            </Suspense>
          </ErrorBoundary>
          </div>
        </main>

        <ThemeQuickModal
          open={showThemeModal}
          onClose={() => setShowThemeModal(false)}
          appearance={appearance}
          wallpaperUrl={wallpaperUrl}
          onChangeAppearance={updateAppearance}
          onSelectSkin={selectSkin}
          onUploadWallpaper={uploadWallpaper}
          onClearWallpaper={clearWallpaper}
          notify={notify}
        />

        <div className="pointer-events-none fixed bottom-5 right-5 z-[60] flex w-80 flex-col gap-2">
          {toasts.map((toast) => (
            <div
              key={toast.id}
              className="ws-glass-card pointer-events-auto flex items-start gap-2.5 rounded-xl border border-slate-200/80 bg-white px-4 py-3 text-xs text-slate-700 shadow-float"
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
