import { useEffect, useState } from "react";
import { FileText, FolderOpen, Loader2, RefreshCw } from "lucide-react";
import { api } from "../../lib/api";
import type { Goal } from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import { Modal } from "../../components/ui";
import { MarkdownView } from "../../components/Markdown";
import { deliveryFiles, normalizePath, type DeliveryFile } from "./deliveryFiles";

type Props = {
  goal: Pick<Goal, "id" | "title" | "currentState">;
  path?: string;
  label?: string;
  className?: string;
};

// 看板中的路径只用于定位列表项，不能直接传给系统打开。
export function GoalStateText({ goal }: Props) {
  return goal.currentState.split(/(\r?\n)/).map((line, i) => {
    const match = line.trim().match(/^交付(?:文件|产物|成果)[：: \t]+`?((?:[A-Za-z]:[\\/]|\/)[^`]+\.[a-zA-Z0-9]+)`?$/);
    if (!match) return line;
    const path = match[1];
    return <GoalDeliveriesButton key={i} goal={goal} path={path}
      label={`交付文件 · ${normalizePath(path).split("/").pop()}`}
      className="max-w-full break-all text-left text-indigo-700 underline hover:text-indigo-900" />;
  });
}

export function GoalDeliveriesButton({ goal, path, label = "查看交付成果", className }: Props) {
  const [open, setOpen] = useState(false);
  return <>
    <button type="button" onClick={() => setOpen(true)} title={path || "预览交付文件、查看报告或打开所在文件夹"}
      className={cn("inline-flex items-center justify-center gap-1 rounded-lg font-medium transition", className)}>
      {path ? <FileText size={12} /> : <FolderOpen size={14} />}
      {label}
    </button>
    {open && <Modal open title="交付成果" description={goal.title} width="max-w-6xl" onClose={() => setOpen(false)}>
      <DeliveryBrowser goal={goal} path={path} />
    </Modal>}
  </>;
}

function DeliveryBrowser({ goal, path }: Props) {
  const [files, setFiles] = useState<DeliveryFile[]>([]);
  const [selection, setSelection] = useState(path ? normalizePath(path) : "");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [refresh, setRefresh] = useState(0);
  useEffect(() => {
    let active = true;
    setLoading(true);
    setError("");
    api.getGoalDeliveries(goal.id).then(data => {
      if (active) setFiles(deliveryFiles(data, goal.currentState));
    }).catch(e => {
      if (active) setError(errText(e));
    }).finally(() => {
      if (active) setLoading(false);
    });
    return () => { active = false; };
  }, [goal.id, goal.currentState, refresh]);

  const selected = selection ? files.find(f => f.path === selection) : files[0];
  return <div className="flex h-[65vh] min-h-0 gap-4 text-xs text-slate-700">
    <aside className="flex w-[30%] min-w-48 flex-col rounded-xl border border-slate-200 bg-slate-50">
      <div className="flex items-center justify-between border-b border-slate-200 px-3 py-2">
        <strong>交付文件</strong>
        <button type="button" className="inline-flex items-center gap-1 text-indigo-600"
          disabled={loading} onClick={() => setRefresh(r => r + 1)}>
          <RefreshCw size={12} />刷新
        </button>
      </div>
      {!loading && !error && <div className="overflow-y-auto p-2">
        {files.map((file, i) => <div key={file.path}>
          {file.group !== files[i - 1]?.group &&
            <h4 className="px-2 pb-1 pt-2 text-[11px] font-semibold text-slate-500">{file.group}</h4>}
          <button type="button" title={file.path} aria-pressed={file === selected}
            onClick={() => setSelection(file.path)}
            className={cn("mb-1 block w-full rounded-lg px-2 py-2 text-left",
              file === selected ? "bg-indigo-100 text-indigo-800" : "hover:bg-white")}>
            <span className="block break-all font-medium">{file.name}</span>
            <span className="mt-1 block truncate text-[11px] opacity-75">
              {file.stage > 0 && `阶段 ${file.stage} · `}{file.source}
            </span>
          </button>
        </div>)}
      </div>}
    </aside>
    <section className="flex min-w-0 flex-1 flex-col" aria-live="polite">
      {loading ? <p className="flex items-center gap-2"><Loader2 size={16} className="animate-spin" />正在读取交付文件…</p>
        : error ? <p role="alert">加载失败，请刷新重试。{error}</p>
        : selected ? <FilePreview key={selected.path} file={selected} />
        : selection ? <p className="break-all">未在关联工作单中找到 {selection}，请核对路径或从左侧选择其他文件。</p>
        : <p className="m-auto text-slate-500">暂无交付文件。关联工作单生成产物或汇编报告后，可在这里查看。</p>}
    </section>
  </div>;
}

function FilePreview({ file }: { file: DeliveryFile }) {
  const [body, setBody] = useState<string>();
  const [error, setError] = useState("");
  const [folderError, setFolderError] = useState("");
  const { taskId, relPath, dir } = file;
  useEffect(() => {
    if (!taskId || !relPath) return;
    let active = true;
    api.readTaskArtifact(taskId, relPath).then(text => {
      if (active) setBody(text);
    }).catch(e => {
      if (active) setError(errText(e));
    });
    return () => { active = false; };
  }, [taskId, relPath]);
  const content = taskId ? body : file.report;
  return <>
    <div className="mb-3 flex items-center justify-between gap-2">
      <div className="min-w-0">
        <h4 className="break-all text-sm font-semibold">{file.name}</h4>
        <p className="mt-1 break-all text-[11px] text-slate-500">{file.path}</p>
      </div>
      {dir && <button type="button" className="inline-flex shrink-0 items-center gap-1 rounded-lg bg-indigo-600 px-3 py-2 font-medium text-white hover:bg-indigo-700"
        onClick={() => { setFolderError(""); void api.openOutputDir(dir).catch(e => setFolderError(errText(e))); }}>
        <FolderOpen size={14} />打开所在文件夹
      </button>}
    </div>
    {folderError && <p role="alert" className="mb-2 text-rose-700">{folderError}</p>}
    {file.truncated && <p className="mb-2 text-amber-700">该工作单的文件列表已截断，请打开所在文件夹查看全部文件。</p>}
    <div className="flex-1 overflow-auto rounded-xl border border-slate-200 bg-white p-5">
      {file.folderOnly ? <p>文件位于更深的子目录，请打开所在文件夹查看。</p>
        : !dir ? <p>在关联工作单的文件列表中未找到此文件，请核对上方路径。</p>
        : error ? <p>{error}</p>
        : content === null ? <p>无法预览交付报告，请打开所在文件夹核对。</p>
        : content === undefined ? <p>正在加载预览…</p>
        : !content ? <p>文件为空。</p>
        : file.kind === "image" ? <img src={content} alt={file.name} className="max-w-full" />
        : file.kind === "markdown" ? <div className="markdown-body"><MarkdownView content={content} /></div>
        : <pre className="whitespace-pre-wrap break-words">{content}</pre>}
    </div>
  </>;
}
