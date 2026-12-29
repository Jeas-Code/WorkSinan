import { useContext, useEffect, useState } from "react";
import { DraftWorkspace, draftFiles, draftLabels, draftText, listDrafts, removeDrafts, type DraftRecord } from "../lib/drafts";
import { useConfirm } from "../lib/confirm";
import { errText } from "../lib/utils";
import { Modal, SecondaryButton, inputClass } from "./ui";

export function DraftBox({ open, onClose }: {open: boolean; onClose: () => void}) {
  const workspace = useContext(DraftWorkspace);
  const [rows, setRows] = useState<DraftRecord[]>([]);
  const [submitted, setSubmitted] = useState(false);
  const [search, setSearch] = useState("");
  const [checked, setChecked] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [version, setVersion] = useState(0);
  const confirm = useConfirm();
  useEffect(() => {
    if (!open || !workspace) {
      setRows([]);
      return;
    }
    let active = true;
    setLoading(true);
    setChecked([]);
    setError("");
    listDrafts(workspace).then(items => { if (active) setRows(items); })
      .catch(e => { if (active) setError(errText(e)); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [workspace, open, version]);

  const visible = rows.filter(r => r.submitted === submitted &&
    [r.title, draftLabels[r.kind], draftText(r)].join(" ").toLowerCase().includes(search.trim().toLowerCase()));
  const selected = visible.filter(r => checked.includes(r.id));
  const remove = async () => {
    if (!selected.length || !(await confirm({
      title: "永久删除所选本机草稿",
      message: `将移除 ${selected.length} 条草稿和随附的本地副本。已发送的消息、正式任务、文档和原始文件不受影响。正在编辑的内容不会被清空。`,
      danger: true,
    }))) return;
    try {
      const count = await removeDrafts(selected);
      setRows(prev => prev.filter(r => !selected.includes(r)));
      setChecked([]);
      if (count !== selected.length) setError("部分草稿已变化，未删除。请刷新后核对。");
    } catch (e) { setError(errText(e)); }
  };

  return (
    <Modal open={open} title="草稿箱" width="max-w-3xl" onClose={onClose}
      description="仅本机保存，直到你主动删除。回到原会话、文档或表单即可恢复未完成的内容。"
      footer={<>
        <span className="mr-auto text-xs text-slate-500">本工作区共 {rows.length} 条</span>
        <SecondaryButton onClick={() => setVersion(v => v + 1)}>刷新</SecondaryButton>
        <SecondaryButton disabled={!selected.length} onClick={() => void remove()}>删除所选（{selected.length}）</SecondaryButton>
        <SecondaryButton onClick={onClose}>关闭</SecondaryButton>
      </>}>
      <div className="mb-3 flex items-center gap-2">
        {[false, true].map(s => <button key={String(s)} aria-pressed={submitted === s}
          onClick={() => {setSubmitted(s);setChecked([]);}}
          className="shrink-0 rounded-lg px-3 py-2 text-sm text-slate-600 aria-pressed:bg-indigo-100 aria-pressed:text-indigo-800">
          {s ? "已提交" : "未完成"} {rows.filter(r => r.submitted === s).length}
        </button>)}
        <input type="search" value={search} className={inputClass} placeholder="搜索标题、类型或正文"
          onChange={e => { setSearch(e.target.value); setChecked([]); }} />
      </div>
      {error && <p role="alert" className="text-sm text-rose-600">{error}</p>}
      {loading ? <p>读取中…</p> : !error && !visible.length && <p className="p-8 text-center text-sm text-slate-500">
        {search ? "未找到匹配的草稿" : "这里还没有草稿"}</p>}
      {visible.map(row => (
        <div key={row.id} className="flex items-start gap-3 border-t border-slate-200 py-3">
          <input type="checkbox" className="mt-1" checked={checked.includes(row.id)} aria-label={`选择 ${row.title}`}
            onChange={e => setChecked(e.target.checked ? [...checked, row.id] : checked.filter(id => id !== row.id))} />
          <details className="min-w-0 flex-1 text-sm text-slate-800">
            <summary className="cursor-pointer break-words">
              {draftLabels[row.kind]} · {row.title || "未命名"}
              <span className="ml-2 text-xs text-slate-500">{new Date(row.updated).toLocaleString()} · {draftFiles(row).length} 件附件</span>
            </summary>
            <div className="mt-2 max-h-52 select-text overflow-auto whitespace-pre-wrap break-words rounded-lg bg-slate-50 p-3">
              {draftText(row)}
              {draftFiles(row).map((name,i) => <p key={i} className="text-xs text-slate-500">附件 · {name}</p>)}
            </div>
          </details>
        </div>
      ))}
    </Modal>
  );
}
