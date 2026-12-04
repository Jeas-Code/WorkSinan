import { useEffect, useState } from "react";
import { Loader2 } from "lucide-react";
import { api } from "../../../lib/api";
import type { TaskRun, ToastTone } from "../../../lib/types";
import { cn, errText } from "../../../lib/utils";
import { runDuration } from "../helpers";

interface HistoryTabProps {
  taskId: string;
  notify: (message: string, tone?: ToastTone) => void;
}

export function HistoryTab({ taskId, notify }: HistoryTabProps) {
  const [runs, setRuns] = useState<TaskRun[]>([]);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    let active = true;
    setLoading(true);
    api
      .listTaskRuns(taskId)
      .then((data) => {
        if (active) setRuns(data);
      })
      .catch((error) => notify(errText(error), "error"))
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [taskId, notify]);

  return (
    <div className="min-h-0 flex-1 overflow-auto px-5 py-3">
      {loading ? (
        <div className="flex justify-center py-6 text-slate-500">
          <Loader2 size={16} className="animate-spin" />
        </div>
      ) : runs.length === 0 ? (
        <p className="py-6 text-center text-[11px] text-slate-500">
          该任务还没有执行记录
        </p>
      ) : (
        <table className="w-full min-w-[760px] text-left text-[11.5px]">
          <thead className="text-[10.5px] uppercase tracking-wide text-slate-500">
            <tr>
              <th className="px-2 py-2 font-medium">#</th>
              <th className="px-2 py-2 font-medium">工具</th>
              <th className="px-2 py-2 font-medium">模式</th>
              <th className="px-2 py-2 font-medium">PID</th>
              <th className="px-2 py-2 font-medium">退出码</th>
              <th className="px-2 py-2 font-medium">开始</th>
              <th className="px-2 py-2 font-medium">结束</th>
              <th className="px-2 py-2 font-medium">耗时</th>
            </tr>
          </thead>
          <tbody>
            {runs.map((run) => (
              <tr key={run.id} className="border-t border-white/5 text-slate-400">
                <td className="px-2 py-2 font-mono">{run.id}</td>
                <td className="px-2 py-2">{run.toolKey ?? "—"}</td>
                <td className="px-2 py-2">{run.mode ?? "—"}</td>
                <td className="px-2 py-2 font-mono">{run.pid ?? "—"}</td>
                <td
                  className={cn(
                    "px-2 py-2 font-mono",
                    run.exitCode === 0
                      ? "text-emerald-400"
                      : run.exitCode === null
                        ? "text-slate-500"
                        : "text-rose-400",
                  )}
                >
                  {run.exitCode ?? "运行中"}
                </td>
                <td className="whitespace-nowrap px-2 py-2">{run.startedAt ?? "—"}</td>
                <td className="whitespace-nowrap px-2 py-2">{run.finishedAt ?? "—"}</td>
                <td className="px-2 py-2">{runDuration(run)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
