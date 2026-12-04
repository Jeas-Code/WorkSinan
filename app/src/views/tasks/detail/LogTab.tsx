import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../../../lib/api";
import type { TaskLogEvent, ToastTone } from "../../../lib/types";
import { errText } from "../../../lib/utils";

/** 单次在内存中保留的日志上限（约 512KB），避免长时间高吞吐任务撑爆前端渲染 */
const MAX_IN_MEMORY_LOG_CHARS = 512 * 1024;

interface LogTabProps {
  taskId: string;
  notify: (message: string, tone?: ToastTone) => void;
}

export function LogTab({ taskId, notify }: LogTabProps) {
  const [logText, setLogText] = useState("");
  const [loading, setLoading] = useState(true);
  const preRef = useRef<HTMLPreElement>(null);

  // 高频日志流按动画帧合并刷入，避免 CLI 每秒数百行输出时触发同步重渲染风暴
  useEffect(() => {
    let active = true;
    let pendingLines: string[] = [];
    let rafId: number | null = null;

    const flushPending = () => {
      rafId = null;
      if (!active || pendingLines.length === 0) return;
      const chunk = `${pendingLines.join("\n")}\n`;
      pendingLines = [];
      setLogText((prev) => {
        const next = `${prev}${chunk}`;
        if (next.length > MAX_IN_MEMORY_LOG_CHARS) {
          return `…（日志较长，前端仅保留末尾内容，完整日志请查看产物目录 run.log）\n${next.slice(-MAX_IN_MEMORY_LOG_CHARS)}`;
        }
        return next;
      });
    };

    setLoading(true);
    api
      .getTaskLog(taskId)
      .then((content) => {
        if (!active) return;
        const trimmed =
          content.length > MAX_IN_MEMORY_LOG_CHARS
            ? `…（日志较长，前端仅保留末尾内容，完整日志请查看产物目录 run.log）\n${content.slice(-MAX_IN_MEMORY_LOG_CHARS)}`
            : content;
        setLogText(trimmed);
      })
      .catch((error) => notify(errText(error), "error"))
      .finally(() => {
        if (active) setLoading(false);
      });

    const unlisten = listen<TaskLogEvent>("task-log", (event) => {
      if (event.payload.taskId !== taskId) return;
      pendingLines.push(event.payload.line);
      if (rafId === null) {
        rafId = window.requestAnimationFrame(flushPending);
      }
    });

    return () => {
      active = false;
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      pendingLines = [];
      void unlisten.then((fn) => fn());
    };
  }, [taskId, notify]);

  useEffect(() => {
    const node = preRef.current;
    if (node) node.scrollTop = node.scrollHeight;
  }, [logText]);

  return (
    <pre
      ref={preRef}
      className="terminal-scroll flex-1 overflow-auto whitespace-pre-wrap break-words px-5 py-3 font-mono text-[11.5px] leading-5 text-slate-300"
    >
      {loading ? "正在加载日志…" : logText || "暂无日志输出"}
    </pre>
  );
}
