import { useEffect, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { FolderOpen, FolderSearch, History, X } from "lucide-react";
import type { ToastTone } from "../../../lib/types";
import { errText } from "../../../lib/utils";
import { Field, inputClass, SecondaryButton } from "../../../components/ui";
import {
  readWorkDirHistory,
  rememberWorkDir,
  workDirLabel,
  writeWorkDirHistory,
} from "../helpers";
import { IconAction } from "../TaskWidgets";

interface WorkDirFieldProps {
  value: string;
  onChange: (next: string) => void;
  open: boolean;
  notify: (message: string, tone?: ToastTone) => void;
}

export function WorkDirField({
  value,
  onChange,
  open,
  notify,
}: WorkDirFieldProps) {
  const [workDirHistory, setWorkDirHistory] = useState<string[]>([]);
  const [historyOpen, setHistoryOpen] = useState(false);

  useEffect(() => {
    if (!open) return;
    setWorkDirHistory(readWorkDirHistory());
    setHistoryOpen(false);
  }, [open]);

  // 历史下拉点外部自动收起，避免挡住下面的标签与文档区
  useEffect(() => {
    if (!historyOpen) return;
    const handle = (event: MouseEvent) => {
      const target = event.target as HTMLElement | null;
      if (!target?.closest("[data-workdir-history]")) setHistoryOpen(false);
    };
    document.addEventListener("mousedown", handle);
    return () => document.removeEventListener("mousedown", handle);
  }, [historyOpen]);

  const pickWorkDir = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择 AI 工作目录",
      });
      if (typeof picked === "string") {
        onChange(picked);
        setWorkDirHistory(rememberWorkDir(picked));
      }
    } catch (error) {
      notify(`选择目录失败：${errText(error)}`, "error");
    }
  };

  const pickHistoryDir = (path: string) => {
    onChange(path);
    setWorkDirHistory(rememberWorkDir(path));
    setHistoryOpen(false);
  };

  const forgetHistoryDir = (path: string) => {
    const next = readWorkDirHistory().filter((item) => item !== path);
    writeWorkDirHistory(next);
    setWorkDirHistory(next);
  };

  return (
    <Field label="AI 工作目录" hint="可选，选中后 AI 可读写">
      <div className="flex items-center gap-2">
        <input
          value={value}
          onChange={(event) => onChange(event.target.value)}
          placeholder="选择代码项目或资料目录，AI 会按任务检索并修改其中内容"
          className={inputClass}
        />
        <SecondaryButton onClick={() => void pickWorkDir()} className="shrink-0">
          <FolderSearch size={13} /> 选择目录
        </SecondaryButton>
        {workDirHistory.length > 0 ? (
          <div
            className="relative shrink-0"
            title="从最近使用的目录中快速选择"
            data-workdir-history
          >
            <SecondaryButton
              onClick={() => setHistoryOpen((prev) => !prev)}
              className="whitespace-nowrap"
            >
              <History size={13} /> 历史
            </SecondaryButton>
            {historyOpen ? (
              <div className="absolute right-0 top-full z-20 mt-1 w-80 overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xl">
                <div className="flex items-center justify-between border-b border-slate-100 px-3 py-2 text-[11px] text-slate-400">
                  <span>最近使用的目录</span>
                  <span>点击填入</span>
                </div>
                <ul className="max-h-60 overflow-y-auto py-1">
                  {workDirHistory.map((path) => (
                    <li key={path} className="group flex items-center gap-1 px-1">
                      <button
                        type="button"
                        onClick={() => pickHistoryDir(path)}
                        title={path}
                        className="flex min-w-0 flex-1 items-start gap-2 rounded-lg px-2 py-2 text-left transition hover:bg-slate-50"
                      >
                        <FolderOpen size={13} className="mt-0.5 shrink-0 text-slate-400" />
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-xs font-medium text-slate-700">
                            {workDirLabel(path)}
                          </span>
                          <span className="block truncate text-[10.5px] text-slate-400">
                            {path}
                          </span>
                        </span>
                      </button>
                      <button
                        type="button"
                        onClick={() => forgetHistoryDir(path)}
                        title="从历史中移除"
                        className="shrink-0 rounded p-1 text-slate-300 opacity-0 transition hover:text-rose-500 group-hover:opacity-100"
                      >
                        <X size={12} />
                      </button>
                    </li>
                  ))}
                </ul>
              </div>
            ) : null}
          </div>
        ) : null}
        {value ? (
          <IconAction title="清除工作目录" onClick={() => onChange("")}>
            <X size={14} />
          </IconAction>
        ) : null}
      </div>
      <p className="mt-1 text-[11px] leading-4 text-amber-600/90">
        选中后 AI 会以该目录为工作目录，可按任务修改项目文件（仅改动相关内容）；交付产物仍写入任务产物目录。
      </p>
    </Field>
  );
}
