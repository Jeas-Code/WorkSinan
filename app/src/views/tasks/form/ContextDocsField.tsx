import { useEffect, useMemo, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { CalendarDays, FileText, FolderSearch, Loader2 } from "lucide-react";
import { api } from "../../../lib/api";
import type { DocumentItem, ToastTone } from "../../../lib/types";
import { cn, errText, parseTags } from "../../../lib/utils";
import { inputClass, SecondaryButton } from "../../../components/ui";

interface ContextDocsFieldProps {
  documents: DocumentItem[];
  selectedDocs: string[];
  onChange: (next: string[]) => void;
  onDocumentsChanged: () => void;
  open: boolean;
  notify: (message: string, tone?: ToastTone) => void;
}

export function ContextDocsField({
  documents,
  selectedDocs,
  onChange,
  onDocumentsChanged,
  open,
  notify,
}: ContextDocsFieldProps) {
  const [docQuery, setDocQuery] = useState("");
  const [importingDocs, setImportingDocs] = useState(false);

  useEffect(() => {
    if (open) setDocQuery("");
  }, [open]);

  const filteredDocs = useMemo(() => {
    const query = docQuery.trim().toLowerCase();
    if (!query) return documents;
    return documents.filter(
      (doc) =>
        doc.title.toLowerCase().includes(query) ||
        doc.relPath.toLowerCase().includes(query) ||
        doc.tags.toLowerCase().includes(query),
    );
  }, [documents, docQuery]);

  const toggleDoc = (id: string) => {
    onChange(
      selectedDocs.includes(id)
        ? selectedDocs.filter((item) => item !== id)
        : [...selectedDocs, id],
    );
  };

  /** 关联知识库时可直接选一个本地目录，把里面的文档批量导入并自动勾选 */
  const importKnowledgeDir = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择要导入知识库的本地目录",
      });
      if (typeof picked !== "string") return;
      setImportingDocs(true);
      const result = await api.importDocuments("knowledge", [picked]);
      const ids = result.imported.map((doc) => doc.id);
      onChange([...new Set([...selectedDocs, ...ids])]);
      onDocumentsChanged();
      if (result.imported.length === 0) {
        const reason = result.skipped[0]?.reason ?? "目录里没有可导入的文档";
        notify(`没有导入任何文档：${reason}`, "error");
      } else {
        const skipped = result.skipped.length
          ? `，跳过 ${result.skipped.length} 个（${result.skipped[0].reason}）`
          : "";
        notify(`已导入 ${result.imported.length} 篇文档并自动勾选${skipped}`, "success");
      }
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setImportingDocs(false);
    }
  };

  return (
    <div>
      <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2">
        <span className="text-xs font-medium text-slate-600">
          关联知识库 / 会议文档
        </span>
        <span className="flex items-center gap-2 text-[11px] text-slate-400">
          已选 {selectedDocs.length} 篇
          <SecondaryButton
            onClick={() => void importKnowledgeDir()}
            disabled={importingDocs}
            className="px-2 py-1"
            title="选择本地目录，批量导入其中的 md / txt / Word / Excel 文档"
          >
            {importingDocs ? (
              <Loader2 size={12} className="animate-spin" />
            ) : (
              <FolderSearch size={12} />
            )}
            从本地目录导入
          </SecondaryButton>
        </span>
      </div>
      <input
        value={docQuery}
        onChange={(event) => setDocQuery(event.target.value)}
        placeholder="搜索标题、路径或标签…"
        className={cn(inputClass, "mb-2")}
      />
      <div className="max-h-52 overflow-y-auto rounded-xl border border-slate-200">
        {filteredDocs.length === 0 ? (
          <p className="px-3 py-6 text-center text-xs text-slate-400">
            没有可用的知识或会议文档，可点右上角「从本地目录导入」批量导入
          </p>
        ) : (
          filteredDocs.map((doc) => {
            const checked = selectedDocs.includes(doc.id);
            return (
              <button
                key={doc.id}
                type="button"
                onClick={() => toggleDoc(doc.id)}
                className={cn(
                  "flex w-full items-start gap-2.5 border-b border-slate-100 px-3 py-2.5 text-left transition last:border-b-0",
                  checked ? "bg-indigo-50/60" : "hover:bg-slate-50",
                )}
              >
                <span
                  className={cn(
                    "mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded border text-[10px] text-white",
                    checked
                      ? "border-indigo-600 bg-indigo-600"
                      : "border-slate-300 bg-white",
                  )}
                >
                  {checked ? "✓" : ""}
                </span>
                <span className="min-w-0 flex-1">
                  <span className="flex items-center gap-1.5">
                    {doc.docType === "knowledge" ? (
                      <FileText size={12} className="text-indigo-500" />
                    ) : (
                      <CalendarDays size={12} className="text-violet-500" />
                    )}
                    <span className="truncate text-xs font-medium text-slate-700">
                      {doc.title}
                    </span>
                  </span>
                  <span className="mt-0.5 flex items-center gap-2 truncate text-[10px] text-slate-400">
                    {doc.relPath}
                    {parseTags(doc.tags).length > 0
                      ? ` · ${parseTags(doc.tags).slice(0, 3).join(" / ")}`
                      : ""}
                  </span>
                </span>
              </button>
            );
          })
        )}
      </div>
    </div>
  );
}
