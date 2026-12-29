import { matchingSections } from "./workbench/settings";
import { useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  FolderOpen,
  FolderSearch,
  Loader2,
  RefreshCw,
  Save,
  Trash2,
} from "lucide-react";
import { api } from "../lib/api";
import type {
  AppearanceConfig,
  Bootstrap,
  ThemeSkin,
  ToastTone,
} from "../lib/types";
import { cn, errText } from "../lib/utils";
import {
  PrimaryButton,
  SecondaryButton,
  SectionCard,
  textareaClass,
  Toggle,
} from "../components/ui";
import { useConfirm } from "../lib/confirm";
import { AppearanceSection } from "./settings/AppearanceSection";
import { TrashSection } from "./settings/TrashSection";
import { SchedulerSection } from "./settings/SchedulerSection";
import { TriggersSection } from "./settings/TriggersSection";
import { McpSection } from "./settings/McpSection";
import { CloudLlmSection } from "./settings/CloudLlmSection";
import { DesktopAutomationSection } from "./settings/DesktopAutomationSection";
import { ImPushSection } from "./settings/ImPushSection";
import { WatchFoldersSection } from "./settings/WatchFoldersSection";
import { WorkspaceSyncSection } from "./settings/WorkspaceSyncSection";
import { QuickCaptureSection } from "./settings/QuickCaptureSection";
import { UpdateSection } from "./settings/UpdateSection";

interface Props {
  initialSection?: string;
  bootstrap: Bootstrap;
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
  appearance: AppearanceConfig;
  wallpaperUrl: string | null;
  onChangeAppearance: (patch: Partial<AppearanceConfig>) => void;
  onSelectSkin: (skin: ThemeSkin) => void;
  onUploadWallpaper: (dataUrl: string) => Promise<void>;
  onClearWallpaper: () => Promise<void>;
}

export default function SettingsView({
  initialSection,
  bootstrap,
  refreshBootstrap,
  notify,
  appearance,
  wallpaperUrl,
  onChangeAppearance,
  onSelectSkin,
  onUploadWallpaper,
  onClearWallpaper,
}: Props) {
  const confirm = useConfirm();
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState(initialSection ?? "appearance");
  const panel = useRef<HTMLDivElement>(null);
  const sections = matchingSections(filter);
  const goTo = (id: string) => {
    setSelected(id);
    panel.current?.querySelector<HTMLElement>("#setting-" + id)?.scrollIntoView({ block: "start" });
  };
  useEffect(() => {
    if (initialSection) goTo(initialSection);
  }, [initialSection]);
  const [yamlText, setYamlText] = useState(bootstrap.toolsYaml);
  const [savingYaml, setSavingYaml] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [autostart, setAutostart] = useState(false);
  const [savingAutostart, setSavingAutostart] = useState(false);

  useEffect(() => {
    api
      .getAutostart()
      .then(setAutostart)
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    setYamlText(bootstrap.toolsYaml);
  }, [bootstrap.toolsYaml]);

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

  const chooseWorkspace = async () => {
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "选择 WorkSinan 工作区目录",
      });
      if (typeof picked !== "string") return;
      if (
        !(await confirm({
          title: "切换工作区",
          message: `确定切换到工作区：\n${picked}\n\n将重新加载该目录下的数据库与文档索引。`,
        }))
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

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-start justify-between gap-4 border-b border-slate-200 bg-white/85 px-8 py-6 backdrop-blur">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-slate-900">系统设置</h1>
          <p className="mt-1 text-xs text-slate-500">
            个性化主题皮肤、工作区目录、主动巡检策略、工具注册表与本地 MCP 接入
          </p>
        </div>
      </header>

      <div className="flex min-h-0 flex-1">
        <aside className="w-48 shrink-0 overflow-y-auto border-r border-slate-200 p-3">
          <input value={filter} onChange={e => setFilter(e.target.value)}
            onKeyDown={e => { if (e.key === "Enter" && !e.nativeEvent.isComposing && sections[0]) goTo(sections[0].id); }}
            placeholder="搜索设置…" aria-label="搜索设置"
            className="mb-3 w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm" />
          {sections.map(s => (
            <button key={s.id} type="button"
              aria-current={selected === s.id ? "location" : undefined}
              className={cn("block w-full rounded-lg px-3 py-2 text-left text-[13px] hover:bg-slate-100",
                selected === s.id && "bg-indigo-50 font-semibold text-indigo-700")}
              onClick={() => goTo(s.id)}>{s.label}</button>
          ))}
          {!sections.length && <p className="p-2 text-xs text-slate-500">没有匹配的设置项</p>}
        </aside>
        <div ref={panel} className="min-w-0 flex-1 overflow-y-auto px-6 py-5">

        <div className="mx-auto max-w-5xl space-y-5">
          <div id="setting-appearance" className="scroll-mt-5">
            <AppearanceSection
              appearance={appearance}
              wallpaperUrl={wallpaperUrl}
              onChangeAppearance={onChangeAppearance}
              onSelectSkin={onSelectSkin}
              onUploadWallpaper={onUploadWallpaper}
              onClearWallpaper={onClearWallpaper}
              notify={notify}
            />
          </div>

          <div id="setting-workspace" className="scroll-mt-5">
            <SectionCard
              title="工作区目录"
              description="所有知识、会议、任务数据库与产物都保存在工作区中，可随时切换"
              actions={
                <span className="rounded-lg bg-slate-100 px-2 py-1 text-[10px] text-slate-500">
                  个人数据与客户端源码分离
                </span>
              }
            >
              <div className="rounded-2xl border border-slate-200 bg-slate-50/60 px-4 py-3">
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
          </div>

          <div id="setting-watch" className="scroll-mt-5">
            <WatchFoldersSection notify={notify} />
          </div>

          <div id="setting-sync" className="scroll-mt-5">
            <WorkspaceSyncSection
              refreshBootstrap={refreshBootstrap}
              notify={notify}
            />
          </div>

          <div id="setting-trash" className="scroll-mt-5">
            <TrashSection notify={notify} />
          </div>

          <div id="setting-window" className="scroll-mt-5">
            <SectionCard
              title="启动与窗口"
              description="自动记忆窗口大小与位置，并控制是否随系统登录自动启动"
            >
              <div className="flex items-center justify-between gap-4 rounded-2xl border border-slate-200 px-4 py-3">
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
          </div>

          <div id="setting-capture" className="scroll-mt-5">
            <QuickCaptureSection
              bootstrap={bootstrap}
              refreshBootstrap={refreshBootstrap}
              notify={notify}
            />
          </div>

          <div id="setting-update" className="scroll-mt-5">
            <UpdateSection
              bootstrap={bootstrap}
              refreshBootstrap={refreshBootstrap}
              notify={notify}
            />
          </div>

          <div id="setting-cloud" className="scroll-mt-5">
            <CloudLlmSection notify={notify} />
          </div>

          <div id="setting-desktop" className="scroll-mt-5">
            <DesktopAutomationSection
              bootstrap={bootstrap}
              refreshBootstrap={refreshBootstrap}
              notify={notify}
            />
          </div>

          <div id="setting-push" className="scroll-mt-5">
            <ImPushSection
              bootstrap={bootstrap}
              refreshBootstrap={refreshBootstrap}
              notify={notify}
            />
          </div>

          <div id="setting-scheduler" className="scroll-mt-5">
            <SchedulerSection
              bootstrap={bootstrap}
              refreshBootstrap={refreshBootstrap}
              notify={notify}
            />
          </div>

          <div id="setting-trigger" className="scroll-mt-5">
            <TriggersSection bootstrap={bootstrap} notify={notify} />
          </div>

          <div id="setting-tools" className="scroll-mt-5">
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
          </div>

          <div id="setting-mcp" className="scroll-mt-5">
            <McpSection
              bootstrap={bootstrap}
              refreshBootstrap={refreshBootstrap}
              notify={notify}
            />
          </div>

          <p className="pb-6 text-center text-[10.5px] text-slate-400">
            WorkSinan v{bootstrap.appVersion} · 关闭窗口将驻留系统托盘，主动巡检与 MCP 服务保持运行
          </p>
        </div>
        </div>
      </div>
    </div>
  );
}
