import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import {
  CheckCircle2,
  ClipboardCopy,
  FolderOpen,
  FolderSearch,
  Loader2,
  Plug,
  RefreshCw,
  Save,
  Server,
  Settings2,
  Trash2,
  Undo2,
  XCircle,
} from "lucide-react";
import { api } from "../lib/api";
import type {
  Bootstrap,
  McpClient,
  McpSnippet,
  SchedulerStatus,
  ThemeMode,
  ToastTone,
  TrashItem,
} from "../lib/types";
import { cn, errText } from "../lib/utils";
import {
  Field,
  inputClass,
  PrimaryButton,
  SecondaryButton,
  SectionCard,
  textareaClass,
  Toggle,
} from "../components/ui";

interface Props {
  bootstrap: Bootstrap;
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
  theme: ThemeMode;
  onThemeChange: (mode: ThemeMode) => void;
}

function formatTrashSize(size: number): string {
  if (size >= 1024 * 1024) return `${(size / 1024 / 1024).toFixed(1)} MB`;
  if (size >= 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${size} B`;
}

export default function SettingsView({
  bootstrap,
  refreshBootstrap,
  notify,
  theme,
  onThemeChange,
}: Props) {
  const [schedulerEnabled, setSchedulerEnabled] = useState(
    bootstrap.scheduler.enabled,
  );
  const [intervalSeconds, setIntervalSeconds] = useState(
    bootstrap.scheduler.intervalSeconds,
  );
  const [maxConcurrency, setMaxConcurrency] = useState(
    bootstrap.scheduler.maxConcurrency,
  );
  const [savingScheduler, setSavingScheduler] = useState(false);

  const [yamlText, setYamlText] = useState(bootstrap.toolsYaml);
  const [savingYaml, setSavingYaml] = useState(false);

  const [snippet, setSnippet] = useState<McpSnippet | null>(null);
  const [clients, setClients] = useState<McpClient[]>([]);
  const [schedulerStatus, setSchedulerStatus] = useState<SchedulerStatus | null>(null);
  const [restarting, setRestarting] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [writingClient, setWritingClient] = useState("");
  const [trashItems, setTrashItems] = useState<TrashItem[]>([]);
  const [loadingTrash, setLoadingTrash] = useState(false);
  const [busyTrash, setBusyTrash] = useState("");
  const [autostart, setAutostart] = useState(false);
  const [savingAutostart, setSavingAutostart] = useState(false);

  useEffect(() => {
    api
      .getAutostart()
      .then(setAutostart)
      .catch(() => undefined);
  }, []);

  const changeAutostart = async (next: boolean) => {
    setSavingAutostart(true);
    try {
      const value = await api.setAutostart(next);
      setAutostart(value);
      notify(value ? "已开启开机自动启动" : "已关闭开机自动启动", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingAutostart(false);
    }
  };

  const loadTrash = useCallback(async () => {
    setLoadingTrash(true);
    try {
      setTrashItems(await api.listTrash());
    } catch (error) {
      notify(`读取回收站失败：${errText(error)}`, "error");
    } finally {
      setLoadingTrash(false);
    }
  }, [notify]);

  useEffect(() => {
    void loadTrash();
  }, [loadTrash]);

  useEffect(() => {
    setSchedulerEnabled(bootstrap.scheduler.enabled);
    setIntervalSeconds(bootstrap.scheduler.intervalSeconds);
    setMaxConcurrency(bootstrap.scheduler.maxConcurrency);
  }, [
    bootstrap.scheduler.enabled,
    bootstrap.scheduler.intervalSeconds,
    bootstrap.scheduler.maxConcurrency,
  ]);

  useEffect(() => {
    setYamlText(bootstrap.toolsYaml);
  }, [bootstrap.toolsYaml]);

  useEffect(() => {
    api
      .getMcpSnippet()
      .then(setSnippet)
      .catch((error) => notify(errText(error), "error"));
    api
      .detectMcpClients()
      .then(setClients)
      .catch(() => setClients([]));
  }, [bootstrap.mcp.port, notify]);

  useEffect(() => {
    api
      .getSchedulerStatus()
      .then(setSchedulerStatus)
      .catch(() => undefined);
    const unlisten = listen<SchedulerStatus>("scheduler-status", (event) =>
      setSchedulerStatus(event.payload),
    );
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, []);

  const chooseWorkspace = async () => {
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "选择 WorkSinan 工作区目录",
      });
      if (typeof picked !== "string") return;
      if (
        !window.confirm(
          `确定切换到工作区：\n${picked}\n\n将重新加载该目录下的数据库与文档索引。`,
        )
      ) {
        return;
      }
      setSwitching(true);
      await api.setWorkspace(picked);
      await refreshBootstrap();
      notify("工作区已切换", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSwitching(false);
    }
  };

  const saveScheduler = async () => {
    setSavingScheduler(true);
    try {
      await api.updateScheduler(
        schedulerEnabled,
        Math.max(10, intervalSeconds),
        Math.max(1, maxConcurrency),
      );
      await refreshBootstrap();
      notify("主动巡检设置已保存", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingScheduler(false);
    }
  };

  const saveYaml = async () => {
    setSavingYaml(true);
    try {
      await api.saveToolsYaml(yamlText);
      await refreshBootstrap();
      notify("tools.yaml 已保存并生效", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingYaml(false);
    }
  };

  const restartMcp = async () => {
    setRestarting(true);
    try {
      await api.restartMcp();
      await refreshBootstrap();
      notify("MCP Server 已重启", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setRestarting(false);
    }
  };

  const copy = async (text: string, label: string) => {
    try {
      await writeText(text);
      notify(`${label}已复制到剪贴板`, "success");
    } catch (error) {
      notify(`复制失败：${errText(error)}`, "error");
    }
  };

  const writeClientConfig = async (client: McpClient) => {
    if (
      !window.confirm(
        `将把 worksinan 服务器写入：\n${client.path}\n\n已有配置会保留，并自动创建 .bak 备份。`,
      )
    ) {
      return;
    }
    setWritingClient(client.key);
    try {
      const written = await api.writeMcpConfig(client.path);
      setClients(await api.detectMcpClients());
      notify(`已写入配置：${written}`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setWritingClient("");
    }
  };

  const restoreTrash = async (item: TrashItem) => {
    if (
      !window.confirm(
        `确定把「${item.name}」恢复到删除前的原始位置吗？\n如果原位置已存在同名文件，将不会覆盖。`,
      )
    ) {
      return;
    }
    setBusyTrash(item.name);
    try {
      const restored = await api.restoreTrashItem(item.name);
      await loadTrash();
      notify(`已恢复到：${restored}`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyTrash("");
    }
  };

  const emptyAllTrash = async () => {
    if (
      !window.confirm(
        "确定彻底清空回收站吗？其中的文件和任务产物将被永久删除，无法恢复。",
      )
    ) {
      return;
    }
    setBusyTrash("*");
    try {
      const removed = await api.emptyTrash();
      await loadTrash();
      notify(`回收站已清空，共删除 ${removed} 项`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyTrash("");
    }
  };

  const mcpRunning = bootstrap.mcpStatus.running;

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-start justify-between gap-4 border-b border-slate-200 bg-white/85 px-8 py-6 backdrop-blur">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-slate-900">系统设置</h1>
          <p className="mt-1 text-xs text-slate-500">
            管理工作区目录、主动巡检策略、工具注册表与本地 MCP 接入
          </p>
        </div>
      </header>

      <div className="flex-1 overflow-y-auto px-8 py-6">
        <div className="mx-auto max-w-5xl space-y-5">
          <SectionCard
            title="工作区目录"
            description="所有知识、会议、任务数据库与产物都保存在工作区中，可随时切换"
            actions={
              <span className="rounded-md bg-slate-100 px-2 py-1 text-[10px] text-slate-500">
                个人数据与客户端源码分离
              </span>
            }
          >
            <div className="rounded-xl border border-slate-200 bg-slate-50/60 px-4 py-3">
              <p className="break-all font-mono text-xs text-slate-700">
                {bootstrap.workspaceRoot}
              </p>
              <p className="mt-1 break-all font-mono text-[10.5px] text-slate-400">
                产物目录：{bootstrap.outputsRoot}
              </p>
            </div>
            <div className="mt-3 flex items-center gap-2">
              <SecondaryButton onClick={() => void chooseWorkspace()} disabled={switching}>
                {switching ? (
                  <Loader2 size={14} className="animate-spin" />
                ) : (
                  <FolderSearch size={14} />
                )}
                选择工作区目录
              </SecondaryButton>
              <SecondaryButton
                onClick={() =>
                  api.openWorkspaceDir().catch((error) => notify(errText(error), "error"))
                }
              >
                <FolderOpen size={14} /> 在文件管理器中打开
              </SecondaryButton>
              <SecondaryButton
                onClick={() =>
                  api.openTrashDir().catch((error) => notify(errText(error), "error"))
                }
              >
                <Trash2 size={14} /> 打开回收站
              </SecondaryButton>
            </div>
          </SectionCard>

          <SectionCard
            title="回收站"
            description="删除的文档与任务产物会先移入回收站，可在这里恢复或彻底清空"
            actions={
              <SecondaryButton onClick={() => void loadTrash()} disabled={loadingTrash}>
                {loadingTrash ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <RefreshCw size={13} />
                )}
                刷新
              </SecondaryButton>
            }
          >
            {trashItems.length === 0 ? (
              <p className="rounded-xl border border-dashed border-slate-200 bg-slate-50/60 px-4 py-6 text-center text-[11.5px] text-slate-400">
                {loadingTrash ? "正在读取回收站…" : "回收站为空"}
              </p>
            ) : (
              <div className="max-h-64 overflow-y-auto rounded-xl border border-slate-200">
                {trashItems.map((item) => (
                  <div
                    key={item.name}
                    className="flex items-center justify-between gap-3 border-b border-slate-100 px-3 py-2 last:border-b-0"
                  >
                    <div className="min-w-0">
                      <p className="truncate font-mono text-[11px] text-slate-700" title={item.name}>
                        {item.isDir ? "📁 " : ""}
                        {item.name}
                      </p>
                      <p className="mt-0.5 text-[10px] text-slate-400">
                        {item.modifiedAt || "—"} · {formatTrashSize(item.size)}
                      </p>
                    </div>
                    <SecondaryButton
                      onClick={() => void restoreTrash(item)}
                      disabled={busyTrash !== ""}
                    >
                      {busyTrash === item.name ? (
                        <Loader2 size={12} className="animate-spin" />
                      ) : (
                        <Undo2 size={12} />
                      )}
                      恢复
                    </SecondaryButton>
                  </div>
                ))}
              </div>
            )}
            <div className="mt-3 flex items-center justify-between">
              <p className="text-[10.5px] text-slate-400">
                恢复依赖移入回收站时记录的原始路径；原位置已存在同名文件时不会覆盖。
              </p>
              <button
                type="button"
                onClick={() => void emptyAllTrash()}
                disabled={trashItems.length === 0 || busyTrash !== ""}
                className="flex items-center gap-1.5 rounded-lg border border-rose-200 px-3 py-1.5 text-xs text-rose-600 transition hover:bg-rose-50 disabled:cursor-not-allowed disabled:opacity-50"
              >
                {busyTrash === "*" ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Trash2 size={13} />
                )}
                清空回收站
              </button>
            </div>
          </SectionCard>

          <SectionCard
            title="外观"
            description="跟随系统或手动切换浅色 / 深色主题，设置会保存在本机"
          >
            <div className="flex items-center gap-2">
              {(
                [
                  ["system", "跟随系统"],
                  ["light", "浅色"],
                  ["dark", "深色"],
                ] as const
              ).map(([mode, label]) => (
                <button
                  key={mode}
                  type="button"
                  onClick={() => onThemeChange(mode)}
                  className={cn(
                    "rounded-lg border px-3 py-1.5 text-xs transition",
                    theme === mode
                      ? "border-indigo-500 bg-indigo-50 text-indigo-600"
                      : "border-slate-200 text-slate-500 hover:bg-slate-50",
                  )}
                >
                  {label}
                </button>
              ))}
            </div>
          </SectionCard>

          <SectionCard
            title="启动与窗口"
            description="自动记忆窗口大小与位置，并控制是否随系统登录自动启动"
          >
            <div className="flex items-center justify-between gap-4 rounded-xl border border-slate-200 px-4 py-3">
              <div>
                <p className="text-xs text-slate-700">开机自动启动</p>
                <p className="mt-0.5 text-[10.5px] text-slate-400">
                  开启后随系统登录启动并驻留系统托盘；关闭窗口不会退出程序。
                </p>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                {savingAutostart ? (
                  <Loader2 size={13} className="animate-spin text-slate-400" />
                ) : null}
                <Toggle
                  checked={autostart}
                  onChange={(value) => void changeAutostart(value)}
                  label={autostart ? "已开启" : "已关闭"}
                />
              </div>
            </div>
          </SectionCard>

          <SectionCard
            title="主动工作引擎"
            description="定时扫描「待办 + 允许主动执行 + 已分配 CLI 工具」的任务，在额度与并发允许时自动运行"
          >
            <div className="grid grid-cols-3 gap-4">
              <div className="flex flex-col justify-end pb-2">
                <Toggle
                  checked={schedulerEnabled}
                  onChange={setSchedulerEnabled}
                  label="启用主动巡检"
                />
              </div>
              <Field label="巡检周期（秒）" hint="最小 10">
                <input
                  type="number"
                  min={10}
                  value={intervalSeconds}
                  onChange={(event) =>
                    setIntervalSeconds(Number(event.target.value) || 60)
                  }
                  className={inputClass}
                />
              </Field>
              <Field label="最大并发任务数">
                <input
                  type="number"
                  min={1}
                  max={8}
                  value={maxConcurrency}
                  onChange={(event) =>
                    setMaxConcurrency(Number(event.target.value) || 1)
                  }
                  className={inputClass}
                />
              </Field>
            </div>
            <div className="mt-3 rounded-xl border border-slate-200 bg-slate-50/60 px-4 py-3 text-[11px] text-slate-500">
              {schedulerStatus && !schedulerStatus.enabled ? (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
                  <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500">
                    已暂停
                  </span>
                  <span>
                    {schedulerStatus.lastPatrolAt
                      ? `上次巡检：${schedulerStatus.lastPatrolAt}`
                      : "尚未执行巡检"}
                  </span>
                  <span>启用并保存后按周期恢复巡检</span>
                </div>
              ) : schedulerStatus?.lastPatrolAt ? (
                <>
                  <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
                    <span>上次巡检：{schedulerStatus.lastPatrolAt}</span>
                    <span>待办 {schedulerStatus.scanned}</span>
                    <span>派发 {schedulerStatus.dispatched}</span>
                    <span>跳过 {schedulerStatus.skipped.length}</span>
                    {schedulerStatus.nextRunAt ? (
                      <span>下次巡检：{schedulerStatus.nextRunAt}</span>
                    ) : null}
                  </div>
                  {schedulerStatus.skipped.length > 0 ? (
                    <ul className="mt-2 space-y-1 border-t border-slate-200/70 pt-2">
                      {schedulerStatus.skipped.slice(0, 6).map((skip) => (
                        <li key={skip.taskId} className="truncate">
                          · {skip.title}：{skip.reason}
                        </li>
                      ))}
                    </ul>
                  ) : null}
                </>
              ) : (
                <span>尚未执行巡检，启用后按周期运行并在此显示结果</span>
              )}
            </div>
            <div className="mt-3 flex justify-end">
              <PrimaryButton onClick={() => void saveScheduler()} disabled={savingScheduler}>
                {savingScheduler ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Save size={13} />
                )}
                保存巡检设置
              </PrimaryButton>
            </div>
          </SectionCard>

          <SectionCard
            title="AI 工具注册表（config/tools.yaml）"
            description="维护工具名称、执行模式、参数模板、上下文文件名与额度规则；保存前会校验 YAML"
            actions={
              <SecondaryButton onClick={() => setYamlText(bootstrap.toolsYaml)}>
                <RefreshCw size={13} /> 还原
              </SecondaryButton>
            }
          >
            <textarea
              value={yamlText}
              onChange={(event) => setYamlText(event.target.value)}
              spellCheck={false}
              className={cn(
                textareaClass,
                "h-80 resize-none bg-slate-950 font-mono text-[12px] leading-6 text-slate-200 focus:border-indigo-400",
              )}
            />
            <div className="mt-3 flex items-center justify-between">
              <p className="text-[11px] text-slate-400">
                修改 MCP 端口后保存会自动重启服务；工作区根目录请使用上方切换功能。
              </p>
              <PrimaryButton onClick={() => void saveYaml()} disabled={savingYaml}>
                {savingYaml ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Save size={13} />
                )}
                保存 tools.yaml
              </PrimaryButton>
            </div>
          </SectionCard>

          <SectionCard
            title="本地 MCP Server"
            description="仅监听本地环回地址，供 Claude Desktop、Antigravity IDE、Codex 等客户端联动"
            actions={
              <div className="flex items-center gap-1.5 rounded-full bg-slate-100 px-2.5 py-1 text-[10.5px]">
                <span
                  className={cn(
                    "h-1.5 w-1.5 rounded-full",
                    mcpRunning ? "bg-emerald-500" : "bg-rose-500",
                  )}
                />
                <span className={mcpRunning ? "text-emerald-600" : "text-rose-600"}>
                  {mcpRunning ? "运行中" : "未运行"}
                </span>
              </div>
            }
          >
            <div className="rounded-xl border border-slate-200 bg-slate-50/60 p-4">
              <div className="flex items-center gap-2">
                <Server size={15} className="text-indigo-500" />
                <p className="font-mono text-xs text-slate-700">
                  http://{bootstrap.mcp.host}:{bootstrap.mcp.port}/mcp
                </p>
              </div>
              {bootstrap.mcpStatus.error ? (
                <p className="mt-2 flex items-start gap-1.5 text-[11px] text-rose-600">
                  <XCircle size={13} className="mt-0.5 shrink-0" />
                  {bootstrap.mcpStatus.error}
                </p>
              ) : (
                <p className="mt-2 flex items-center gap-1.5 text-[11px] text-slate-500">
                  <CheckCircle2 size={13} className="text-emerald-500" />
                  {bootstrap.mcpStatus.startedAt
                    ? `启动于 ${bootstrap.mcpStatus.startedAt}`
                    : "等待启动"}
                </p>
              )}
              <div className="mt-3 flex flex-wrap items-center gap-2">
                <SecondaryButton
                  onClick={() => void restartMcp()}
                  disabled={restarting}
                >
                  {restarting ? (
                    <Loader2 size={13} className="animate-spin" />
                  ) : (
                    <RefreshCw size={13} />
                  )}
                  重启服务
                </SecondaryButton>
                {snippet ? (
                  <>
                    <SecondaryButton
                      onClick={() => void copy(snippet.json, "MCP JSON 配置")}
                    >
                      <ClipboardCopy size={13} /> 复制 JSON 配置
                    </SecondaryButton>
                    <SecondaryButton
                      onClick={() => void copy(snippet.cli, "Claude MCP 命令")}
                    >
                      <ClipboardCopy size={13} /> 复制 CLI 接入命令
                    </SecondaryButton>
                  </>
                ) : null}
              </div>
            </div>

            {snippet ? (
              <pre className="mt-3 overflow-x-auto rounded-xl bg-slate-950 p-4 font-mono text-[11.5px] leading-5 text-slate-200">
                {snippet.json}
              </pre>
            ) : null}

            <div className="mt-4">
              <div className="mb-2 flex items-center justify-between">
                <p className="text-xs font-medium text-slate-600">一键写入客户端配置</p>
                <span className="text-[10.5px] text-slate-400">
                  自动探测 Claude Desktop / Antigravity 配置文件
                </span>
              </div>
              <div className="space-y-2">
                {clients.map((client) => (
                  <div
                    key={client.key}
                    className="flex items-center justify-between gap-3 rounded-xl border border-slate-200 px-3 py-2.5"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <Plug size={12} className="text-indigo-500" />
                        <span className="text-xs font-medium text-slate-700">
                          {client.name}
                        </span>
                        <span
                          className={cn(
                            "rounded px-1.5 py-0.5 text-[10px]",
                            client.exists
                              ? "bg-emerald-50 text-emerald-600"
                              : "bg-slate-100 text-slate-400",
                          )}
                        >
                          {client.exists ? "已检测到" : "未找到（可创建）"}
                        </span>
                      </div>
                      <p className="mt-0.5 truncate font-mono text-[10px] text-slate-400" title={client.path}>
                        {client.path}
                      </p>
                    </div>
                    <SecondaryButton
                      onClick={() => void writeClientConfig(client)}
                      disabled={writingClient !== ""}
                    >
                      {writingClient === client.key ? (
                        <Loader2 size={12} className="animate-spin" />
                      ) : (
                        <Settings2 size={12} />
                      )}
                      写入
                    </SecondaryButton>
                  </div>
                ))}
              </div>
            </div>
          </SectionCard>

          <p className="pb-6 text-center text-[10.5px] text-slate-400">
            WorkSinan v{bootstrap.appVersion} · 关闭窗口将驻留系统托盘，主动巡检与 MCP 服务保持运行
          </p>
        </div>
      </div>
    </div>
  );
}
