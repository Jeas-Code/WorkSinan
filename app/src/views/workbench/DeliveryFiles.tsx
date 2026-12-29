import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as chooseDir } from "@tauri-apps/plugin-dialog";
import { Download, ExternalLink } from "lucide-react";
import { Modal, inputClass, PrimaryButton, SecondaryButton } from "../../components/ui";
import type { ArtifactInfo } from "../../lib/types";
import { errText } from "../../lib/utils";
import type { WorkItem } from "../../lib/projects";
import { useConfirm } from "../../lib/confirm";

interface Batch {
  id: string;
  items: ArtifactInfo[];
  truncated: boolean;
  error?: string | null;
}

interface Report {
  copied: number;
  skipped: number;
  issues: string[];
}

const formats: Record<string, string> = {
  text: "文本", image: "图片", markdown: "Markdown", binary: "其他文件",
};

export function DeliveryFiles({ tasks, close, show }: {
  tasks: WorkItem[];
  close: () => void;
  show: (id: string) => void;
}) {
  const confirm = useConfirm();
  const [batches, setBatches] = useState<Batch[]>([]);
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const [report, setReport] = useState<Report>();
  const [error, setError] = useState("");
  const [filter, setFilter] = useState("");
  const [kind, setKind] = useState("");
  const [selected, setSelected] = useState(new Set<string>());
  const [limit, setLimit] = useState(100);
  useEffect(() => {
    let live = true;
    invoke<Batch[]>("delivery_files", { ids: tasks.map(t => t.id) }).then(result => {
      if (live) setBatches(result);
    }).catch(e => { if (live) setError(errText(e)); }).finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [tasks]);
  const titles = new Map(tasks.map(t => [t.id, t.title]));
  const excluded = batches.filter(b => b.error || b.truncated || !b.items.length);
  const records = batches.flatMap(b => b.items.map(file => ({
    id: b.id, file, key: b.id + "/" + file.relPath, title: titles.get(b.id) ?? b.id,
  })));
  const visible = records.filter(r => (!kind || r.file.kind === kind) && (r.file.relPath + " " + r.title).toLowerCase().includes(filter.trim().toLowerCase()));
  const selection = batches.map(b => ({
    id: b.id, paths: b.items.filter(f => selected.has(b.id + "/" + f.relPath)).map(f => f.relPath),
  })).filter(item => item.paths.length);
  const exportFiles = async () => {
    if (busy || !selection.length) return;
    setBusy(true); setError(""); setReport(undefined);
    try {
      const destination = await chooseDir({ directory: true, multiple: false, title: "选择工作区外的导出目录" });
      if (typeof destination !== "string") return;
      const message = "从 " + selection.length + " 项任务导出 " + selected.size + " 个文件。\n按任务 ID 和原相对路径保存，不覆盖同名文件。\n\n" + destination;
      if (!await confirm({ title: "确认批量导出", message, confirmLabel: "导出" })) return;
      const result = await invoke<Report>("export_deliveries", { destination, selection });
      setReport(result);
      if (!result.skipped) setSelected(new Set());
    } catch (e) { setError(errText(e)); } finally { setBusy(false); }
  };
  return <Modal open title="交付文件清单" width="max-w-4xl" onClose={() => { if (!busy) close(); }}
    description={tasks.length + " 项任务 · " + records.length + " 个可见文件。每项任务最多显示 500 个文件、3 层子目录。"}
    footer={<>
      <span className="mr-auto text-xs text-slate-500">已选 {selected.size} 个文件，包含筛选外的勾选项</span>
      <SecondaryButton disabled={busy} onClick={() => setSelected(new Set())}>清空勾选</SecondaryButton>
      <PrimaryButton onClick={() => void exportFiles()} disabled={busy || !selection.length}>
        <Download size={14} />{busy ? "处理中…" : "批量导出"}
      </PrimaryButton>
    </>}>
    {loading && <p className="py-4 text-sm text-slate-500">正在汇总交付文件…</p>}
    {error && <p role="alert" className="mb-3 break-all text-xs text-rose-600">{error}</p>}
    {report && <div role="status" className="mb-3 max-h-40 overflow-auto rounded-lg border border-slate-200 p-3 text-xs">
      <b>已导出 {report.copied} 个文件，跳过 {report.skipped} 个</b>
      {report.issues.map((msg, i) => <p key={i} className="break-all text-amber-700">{msg}</p>)}
      {report.skipped > report.issues.length && <p>仅列出部分跳过原因。</p>}
    </div>}
    {excluded.length > 0 && <div className="mb-3 max-h-32 overflow-auto rounded-lg bg-amber-50 p-3 text-xs text-amber-800">
      {excluded.map(b => <p key={b.id} className="break-all">{titles.get(b.id)} · {b.error || (b.truncated ? "目录较大，仅列部分文件" : "没有可用产物")}</p>)}
    </div>}
    {!loading && !!records.length && <>
      <div className="flex items-center gap-3 border-b border-slate-200 pb-3">
        <input value={filter} onChange={e => setFilter(e.target.value)} className={inputClass} placeholder="查找文件名、路径或任务…" />
        <select aria-label="文件类型" value={kind} onChange={e => setKind(e.target.value)} className={inputClass + " max-w-40"}>
          <option value="">全部类型</option>
          {Object.entries(formats).map(([key, label]) => <option value={key} key={key}>{label}</option>)}
        </select>
        <SecondaryButton className="shrink-0" disabled={busy} onClick={() => setSelected(new Set([...selected, ...visible.map(v => v.key)]))}>
          选中匹配项（{visible.length}）
        </SecondaryButton>
      </div>
      {visible.slice(0, limit).map(({ key, file, title, id }) => <div key={key} className="flex items-center gap-3 border-b border-slate-200 py-2">
        <label className="flex min-w-0 flex-1 items-center gap-3">
          <input type="checkbox" checked={selected.has(key)} disabled={busy} onChange={e => {
            const next = new Set(selected); if (e.target.checked) next.add(key); else next.delete(key); setSelected(next);
          }} />
          <span className="min-w-0 text-sm">
            <span className="block truncate" title={file.relPath}>{file.relPath}</span>
            <span className="block truncate text-xs text-slate-500">{title} · {formats[file.kind]} · {file.size.toLocaleString()} 字节</span>
          </span>
        </label>
        <button disabled={busy} onClick={() => show(id)} className="flex items-center gap-1 text-xs text-indigo-600">任务产物<ExternalLink size={13} /></button>
      </div>)}
      {visible.length > limit && <SecondaryButton onClick={() => setLimit(v => v + 100)}>加载更多</SecondaryButton>}
    </>}
  </Modal>;
}
