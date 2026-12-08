import { useCallback, useEffect, useState } from "react";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  Archive,
  GitBranch,
  Loader2,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Upload,
} from "lucide-react";
import { api } from "../../lib/api";
import { useConfirm } from "../../lib/confirm";
import type { GitSyncStatus, ToastTone } from "../../lib/types";
import { errText } from "../../lib/utils";
import {
  inputClass,
  PrimaryButton,
  SecondaryButton,
  SectionCard,
} from "../../components/ui";

function formatSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

interface Props {
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}

export function WorkspaceSyncSection({ refreshBootstrap, notify }: Props) {
  const confirm = useConfirm();
  const [status, setStatus] = useState<GitSyncStatus | null>(null);
  const [remoteUrl, setRemoteUrl] = useState("");
  const [loadingStatus, setLoadingStatus] = useState(false);
  const [syncingGit, setSyncingGit] = useState(false);
  const [rollingBack, setRollingBack] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [importing, setImporting] = useState(false);

  const loadStatus = useCallback(async () => {
    setLoadingStatus(true);
    try {
      const next = await api.getWorkspaceSyncStatus();
      setStatus(next);
      if (next.remoteUrl) {
        setRemoteUrl(next.remoteUrl);
      }
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setLoadingStatus(false);
    }
  }, [notify]);

  useEffect(() => {
    void loadStatus();
  }, [loadStatus]);

  const handleGitSync = async () => {
    setSyncingGit(true);
    try {
      const res = await api.runWorkspaceGitSync(remoteUrl.trim() || null);
      notify(res.message, "success");
      await loadStatus();
    } catch (error) {
      notify(errText(error), "error");
      await loadStatus();
    } finally {
      setSyncingGit(false);
    }
  };

  const handleRollback = async () => {
    if (
      !(await confirm({
        title: "中止冲突并回退到同步前",
        message:
          "将中止当前未完成的 rebase/merge，并回退工作区 Git 状态到最近一次同步前保存的恢复点。确定继续吗？",
      }))
    ) {
      return;
    }
    setRollingBack(true);
    try {
      const next = await api.abortAndRollbackGitSync();
      setStatus(next);
      notify("已中止冲突并回退到同步前恢复点", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setRollingBack(false);
    }
  };

  const handleExportSnapshot = async () => {
    try {
      const today = new Date().toISOString().slice(0, 10);
      const dest = await saveDialog({
        title: "导出文档与脱敏配置快照（.zip）",
        defaultPath: `worksinan-docs-snapshot-${today}.zip`,
        filters: [{ name: "ZIP 压缩包", extensions: ["zip"] }],
      });
      if (typeof dest !== "string" || !dest) return;
      setExporting(true);
      const res = await api.exportWorkspaceSnapshot(dest);
      const secNote =
        res.excludedSecrets && res.excludedSecrets.length > 0
          ? `，已自动排除 ${res.excludedSecrets.length} 个密钥文件`
          : "";
      const sanNote =
        res.sanitizedFiles && res.sanitizedFiles.length > 0
          ? `，已自动脱敏 ${res.sanitizedFiles.join(", ")}`
          : "";
      notify(
        `已导出文档与脱敏配置快照：${res.fileCount} 个文件（${formatSize(res.totalBytes)}）${secNote}${sanNote}`,
        "success",
      );
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setExporting(false);
    }
  };

  const handleImportSnapshot = async () => {
    try {
      const picked = await openDialog({
        title: "选择文档与配置快照文件（.zip）",
        multiple: false,
        filters: [{ name: "ZIP 压缩包", extensions: ["zip"] }],
      });
      if (typeof picked !== "string" || !picked) return;
      if (
        !(await confirm({
          title: "导入文档与配置快照",
          message:
            "将把快照中的知识库、会议纪要、附件与脱敏配置恢复到当前工作区（同名文档会被覆盖；不会覆盖任务数据库 work_assistant.db，也不会导入敏感密钥文件）。确定继续吗？",
        }))
      ) {
        return;
      }
      setImporting(true);
      const res = await api.importWorkspaceSnapshot(picked);
      await refreshBootstrap();
      await loadStatus();
      notify(`已从快照恢复 ${res.restoredFiles} 个文档与配置文件`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setImporting(false);
    }
  };

  return (
    <SectionCard
      title="双机同步与文档配置快照"
      description="支持通过 Git 同步工作区，或导出「文档与脱敏配置快照」跨 Windows / macOS 迁移；自动排除所有 API Key、Webhook 与 IM 密钥"
      actions={
        <SecondaryButton
          onClick={() => void loadStatus()}
          disabled={loadingStatus}
        >
          {loadingStatus ? (
            <Loader2 size={13} className="animate-spin" />
          ) : (
            <RefreshCw size={13} />
          )}
          刷新状态
        </SecondaryButton>
      }
    >
      <div className="space-y-4">
        {/* 安全隔离与范围说明 */}
        <div className="flex items-start gap-2.5 rounded-2xl border border-emerald-200 bg-emerald-50/60 px-3.5 py-2.5 text-[11px] leading-relaxed text-emerald-900">
          <ShieldCheck size={15} className="mt-0.5 shrink-0 text-emerald-600" />
          <div>
            <p className="font-medium">密钥隔离与迁移范围说明</p>
            <p className="mt-0.5 text-emerald-800/90">
              Git 同步与 ZIP 快照均自动排除{" "}
              <code className="rounded bg-white/80 px-1">config/cloud_llm.json</code>
              、敏感密钥文件与任务数据库{" "}
              <code className="rounded bg-white/80 px-1">work_assistant.db</code>
              ，并对{" "}
              <code className="rounded bg-white/80 px-1">tools.yaml</code>{" "}
              中的 Token/Webhook 字段自动脱敏（仅迁移知识库、会议纪要、附件与非敏感配置，不含历史任务/聊天记录）。
            </p>
          </div>
        </div>

        {/* 冲突告警与一键回退 */}
        {status?.hasConflict ? (
          <div className="rounded-2xl border border-rose-200 bg-rose-50/80 p-3.5 text-xs text-rose-900 space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 font-medium">
                <AlertTriangle size={15} className="text-rose-600" />
                <span>检测到未解决的 Git 同步冲突（已锁定同步防止覆盖）</span>
              </div>
              <SecondaryButton
                onClick={() => void handleRollback()}
                disabled={rollingBack}
              >
                {rollingBack ? (
                  <Loader2 size={12} className="animate-spin" />
                ) : (
                  <RotateCcw size={12} />
                )}
                一键中止并回退到同步前
              </SecondaryButton>
            </div>
            {status.conflictFiles && status.conflictFiles.length > 0 ? (
              <div className="rounded-xl bg-white/80 px-3 py-2 font-mono text-[10.5px] text-rose-700">
                冲突文件：{status.conflictFiles.join("、")}
              </div>
            ) : null}
          </div>
        ) : null}

        {/* Git 同步区 */}
        <div className="rounded-2xl border border-slate-200 bg-slate-50/60 p-3.5 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs font-medium text-slate-800">
              <GitBranch size={14} className="text-indigo-500" />
              <span>Git 工作区同步</span>
              {status?.recoveryRef ? (
                <span className="rounded-md bg-slate-200/70 px-1.5 py-0.5 font-mono text-[10px] text-slate-600">
                  恢复点 {status.recoveryRef}
                </span>
              ) : null}
            </div>
            <span className="text-[11px] text-slate-500">
              {status?.message ?? "正在检测 Git 状态…"}
            </span>
          </div>

          {status?.changedFiles && status.changedFiles.length > 0 ? (
            <div className="max-h-24 overflow-y-auto rounded-xl border border-slate-200 bg-white px-3 py-2 font-mono text-[10.5px] text-slate-600">
              {status.changedFiles.map((line, i) => (
                <div key={i} className="truncate">
                  {line}
                </div>
              ))}
            </div>
          ) : null}

          <div className="flex flex-wrap items-center gap-2">
            <input
              value={remoteUrl}
              onChange={(e) => setRemoteUrl(e.target.value)}
              placeholder="Git 远程仓库地址（如 git@github.com:user/worksinan-docs.git）"
              className={`${inputClass} flex-1 min-w-[240px]`}
            />
            <PrimaryButton
              onClick={() => void handleGitSync()}
              disabled={syncingGit || !status?.gitAvailable || status?.hasConflict}
            >
              {syncingGit ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <GitBranch size={13} />
              )}
              一键 Git 同步
            </PrimaryButton>
          </div>
        </div>

        {/* 文档与脱敏配置快照 */}
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-slate-200 px-4 py-3">
          <div>
            <p className="text-xs font-medium text-slate-800">
              离线「文档与脱敏配置快照」（.zip）
            </p>
            <p className="mt-0.5 text-[10.5px] text-slate-400">
              适合无 Git 仓库时的跨机文档迁移；不包含任务数据库与任何云端/IM 密钥。
            </p>
          </div>
          <div className="flex items-center gap-2">
            <SecondaryButton
              onClick={() => void handleExportSnapshot()}
              disabled={exporting}
            >
              {exporting ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <Archive size={13} />
              )}
              导出文档与配置快照
            </SecondaryButton>
            <SecondaryButton
              onClick={() => void handleImportSnapshot()}
              disabled={importing}
            >
              {importing ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <Upload size={13} />
              )}
              导入快照
            </SecondaryButton>
          </div>
        </div>
      </div>
    </SectionCard>
  );
}
