import { useCallback, useEffect, useState } from "react";
import { writeText as writeClipboardText } from "@tauri-apps/plugin-clipboard-manager";
import { Copy, GitBranch, GitCompareArrows, Loader2, RefreshCw } from "lucide-react";
import { api } from "../../../lib/api";
import type { TaskGitDiff, ToastTone } from "../../../lib/types";
import { cn, errText } from "../../../lib/utils";

interface DiffTabProps {
  taskId: string;
  notify: (message: string, tone?: ToastTone) => void;
}

function diffLineClass(line: string): string {
  if (line.startsWith("diff --git") || line.startsWith("index ")) {
    return "bg-slate-800/80 font-semibold text-amber-200";
  }
  if (line.startsWith("+++") || line.startsWith("---")) {
    return "text-slate-300 font-medium";
  }
  if (line.startsWith("@@")) {
    return "bg-sky-500/15 text-sky-300";
  }
  if (line.startsWith("+")) {
    return "bg-emerald-500/12 text-emerald-300";
  }
  if (line.startsWith("-")) {
    return "bg-rose-500/12 text-rose-300";
  }
  return "text-slate-300";
}

export function DiffTab({ taskId, notify }: DiffTabProps) {
  const [data, setData] = useState<TaskGitDiff | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");

  const load = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const res = await api.getTaskGitDiff(taskId);
      setData(res);
    } catch (err) {
      setError(errText(err));
    } finally {
      setLoading(false);
    }
  }, [taskId]);

  useEffect(() => {
    void load();
  }, [load]);

  const copyDiff = async () => {
    if (!data?.diff) return;
    try {
      await writeClipboardText(data.diff);
      notify("已复制 Git Diff 到剪贴板", "success");
    } catch (err) {
      notify(`复制失败：${errText(err)}`, "error");
    }
  };

  if (loading) {
    return (
      <div className="flex flex-1 items-center justify-center text-slate-400">
        <Loader2 className="animate-spin" size={18} />
      </div>
    );
  }

  if (error) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-xs text-rose-300">
        <p>读取 Git Diff 失败：{error}</p>
        <button
          type="button"
          onClick={() => void load()}
          className="rounded-md bg-white/10 px-3 py-1.5 text-slate-200 hover:bg-white/15"
        >
          重试
        </button>
      </div>
    );
  }

  if (!data || !data.isGitRepo) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center text-xs text-slate-400">
        <GitCompareArrows size={24} className="text-slate-500" />
        <p className="text-slate-300">{data?.message || "当前任务无可用的 Git 仓库信息"}</p>
        {data?.workDir ? (
          <p className="font-mono text-[11px] text-slate-500">{data.workDir}</p>
        ) : null}
      </div>
    );
  }

  const lines = data.diff ? data.diff.split("\n") : [];

  return (
    <div className="flex min-h-0 flex-1 flex-col bg-slate-950 text-slate-200">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-white/10 bg-slate-900/60 px-4 py-2 text-[11px]">
        <div className="flex min-w-0 items-center gap-2.5">
          <span className="inline-flex items-center gap-1 rounded bg-indigo-500/20 px-2 py-0.5 font-mono text-indigo-200">
            <GitBranch size={11} /> {data.branch}
          </span>
          <span className="text-slate-400">
            变更文件：<strong className="text-slate-100">{data.changedFiles}</strong>
          </span>
          {data.truncated ? (
            <span className="rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] text-amber-200">
              Diff 较长已截断至 120K 字符
            </span>
          ) : null}
          <span className="truncate font-mono text-[10px] text-slate-500" title={data.workDir}>
            {data.workDir}
          </span>
        </div>
        <div className="flex items-center gap-1.5">
          {data.diff ? (
            <button
              type="button"
              onClick={() => void copyDiff()}
              className="flex items-center gap-1 rounded-md px-2 py-1 text-[11px] text-slate-300 transition hover:bg-white/10 hover:text-white"
            >
              <Copy size={12} /> 复制 Diff
            </button>
          ) : null}
          <button
            type="button"
            onClick={() => void load()}
            className="flex items-center gap-1 rounded-md px-2 py-1 text-[11px] text-slate-300 transition hover:bg-white/10 hover:text-white"
          >
            <RefreshCw size={12} /> 刷新
          </button>
        </div>
      </div>

      {data.message && lines.length === 0 ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-xs text-slate-400">
          <p className="text-slate-300">{data.message}</p>
        </div>
      ) : (
        <div className="min-h-0 flex-1 overflow-auto">
          {data.stat.trim() ? (
            <pre className="border-b border-white/10 bg-slate-900/40 px-4 py-2.5 font-mono text-[11px] leading-5 text-slate-300">
              {data.stat.trimEnd()}
            </pre>
          ) : data.statusShort.trim() ? (
            <pre className="border-b border-white/10 bg-slate-900/40 px-4 py-2.5 font-mono text-[11px] leading-5 text-slate-300">
              {data.statusShort.trimEnd()}
            </pre>
          ) : null}
          {lines.length > 0 ? (
            <div className="py-2 font-mono text-[11.5px] leading-5">
              {lines.map((line, idx) => (
                <div
                  key={idx}
                  className={cn("whitespace-pre px-4", diffLineClass(line))}
                >
                  {line || " "}
                </div>
              ))}
            </div>
          ) : (
            <p className="px-4 py-6 text-xs text-slate-400">
              检测到未跟踪文件或仅暂存区元信息变化，暂无文本行级 Diff。
            </p>
          )}
        </div>
      )}
    </div>
  );
}
