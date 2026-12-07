import { useCallback, useEffect, useState } from "react";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  Archive,
  GitBranch,
  Loader2,
  RefreshCw,
  Upload,
} from "lucide-react";
import { api } from "../../lib/api";
import { useConfirm } from "../../lib/confirm";
import type { GitSyncStatus, ToastTone } from "../../lib/types";
import { errText } from "../../lib/utils";

function formatSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}
import {
  inputClass,
  PrimaryButton,
  SecondaryButton,
  SectionCard,
} from "../../components/ui";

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
    } finally {
      setSyncingGit(false);
    }
  };

  const handleExportSnapshot = async () => {
    try {
      const today = new Date().toISOString().slice(0, 10);
      const dest = await saveDialog({
        title: "导出工作区快照（.zip）",
        defaultPath: `worksinan-snapshot-${today}.zip`,
        filters: [{ name: "ZIP 压缩包", extensions: ["zip"] }],
      });
      if (typeof dest !== "string" || !dest) return;
      setExporting(true);
      const res = await api.exportWorkspaceSnapshot(dest);
      notify(
        `已导出工作区快照：${res.fileCount} 个文件（${formatSize(res.totalBytes)}）`,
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
      const src = await openDialog({
        title: "选择要恢复的工作区快照（.zip）",
        multiple: false,
        filters: [{ name: "ZIP 压缩包", extensions: ["zip"] }],
      });
      if (typeof src !== "string" || !src) return;
      if (
        !(await confirm({
          title: "导入工作区快照",
          message:
            "将从快照恢复知识库、会议纪要、资源附件与配置文件（同名文档会被覆盖，随后自动重建全文索引），确定继续吗？",
        }))
      ) {
        return;
      }
      setImporting(true);
      const res = await api.importWorkspaceSnapshot(src);
      await refreshBootstrap();
      notify(`已恢复 ${res.restoredFiles} 个文件并重建索引`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setImporting(false);
    }
  };

  return (
    <SectionCard
      title="双机同步与工作区快照（Windows / macOS）"
      description="通过 Git 仓库同步知识库/会议/配置（自动忽略 SQLite 锁文件），或导出单文件 .zip 快照跨电脑迁移"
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
      <div className="space-y-3">
        <div className="rounded-2xl border border-slate-200 bg-slate-50/60 p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <GitBranch size={14} className="text-indigo-500" />
              <span className="text-xs font-medium text-slate-800">
                Git 工作区同步
              </span>
            </div>
            <span className="text-[11px] text-slate-500">
              {status ? status.message : "正在检测 Git 状态…"}
            </span>
          </div>

          <div className="mt-3 flex flex-wrap items-center gap-2">
            <input
              type="text"
              value={remoteUrl}
              onChange={(e) => setRemoteUrl(e.target.value)}
              placeholder="可选：绑定私有 Git 仓库地址（如 git@github.com:you/worksinan-data.git）"
              className={`${inputClass} min-w-[260px] flex-1`}
            />
            <PrimaryButton
              onClick={() => void handleGitSync()}
              disabled={syncingGit || (status ? !status.gitAvailable : false)}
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

        <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-slate-200 px-4 py-3">
          <div>
            <p className="text-xs font-medium text-slate-700">
              离线 ZIP 快照迁移
            </p>
            <p className="mt-0.5 text-[10.5px] text-slate-400">
              打包 knowledge / meetings / assets / attachments / memories / config，适合在 Windows 与 macOS 之间离线导入。
            </p>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <SecondaryButton
              onClick={() => void handleExportSnapshot()}
              disabled={exporting}
            >
              {exporting ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <Archive size={13} />
              )}
              导出快照 (.zip)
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
              导入快照恢复
            </SecondaryButton>
          </div>
        </div>
      </div>
    </SectionCard>
  );
}
