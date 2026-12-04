import { CalendarDays, FileText, Loader2, Search } from "lucide-react";
import type { DocumentItem } from "../../lib/types";
import { cn, parseTags } from "../../lib/utils";
import { inputClass } from "../ui";

interface DocSidebarProps {
  docType: "knowledge" | "meeting";
  docsCount: number;
  filtered: Array<DocumentItem & { snippet?: string }>;
  selectedRelPath: string | undefined;
  query: string;
  onQueryChange: (value: string) => void;
  allTags: Array<[string, number]>;
  tagFilter: string;
  onTagFilterChange: (value: string) => void;
  loading: boolean;
  searching: boolean;
  hasHits: boolean;
  onSelect: (doc: DocumentItem) => void;
}

export function DocSidebar({
  docType,
  docsCount,
  filtered,
  selectedRelPath,
  query,
  onQueryChange,
  allTags,
  tagFilter,
  onTagFilterChange,
  loading,
  searching,
  hasHits,
  onSelect,
}: DocSidebarProps) {
  return (
    <aside className="flex w-72 shrink-0 flex-col border-r border-slate-200 bg-white">
      <div className="space-y-2 border-b border-slate-100 px-4 py-4">
        <div className="relative">
          <Search
            size={14}
            className="pointer-events-none absolute left-3 top-2.5 text-slate-400"
          />
          <input
            value={query}
            onChange={(event) => onQueryChange(event.target.value)}
            placeholder="搜索标题、正文与标签…"
            className={cn(inputClass, "py-1.5 pl-8 text-xs")}
          />
        </div>
        {allTags.length > 0 ? (
          <div className="flex flex-wrap gap-1">
            <button
              onClick={() => onTagFilterChange("")}
              className={cn(
                "rounded-md px-2 py-0.5 text-[10px] transition",
                tagFilter === ""
                  ? "bg-slate-900 text-white"
                  : "bg-slate-100 text-slate-500 hover:bg-slate-200",
              )}
            >
              全部
            </button>
            {allTags.slice(0, 8).map(([tag, count]) => (
              <button
                key={tag}
                onClick={() => onTagFilterChange(tagFilter === tag ? "" : tag)}
                className={cn(
                  "rounded-md px-2 py-0.5 text-[10px] transition",
                  tagFilter === tag
                    ? "bg-indigo-600 text-white"
                    : "bg-slate-100 text-slate-500 hover:bg-slate-200",
                )}
              >
                {tag} · {count}
              </button>
            ))}
          </div>
        ) : null}
      </div>

      <div className="flex-1 overflow-y-auto">
        {loading ? (
          <div className="flex justify-center py-10 text-slate-400">
            <Loader2 className="animate-spin" size={18} />
          </div>
        ) : filtered.length === 0 ? (
          <p className="px-4 py-8 text-center text-xs text-slate-400">暂无匹配文档</p>
        ) : (
          filtered.map((doc) => {
            const active = selectedRelPath === doc.relPath;
            return (
              <button
                key={doc.id}
                onClick={() => onSelect(doc)}
                className={cn(
                  "w-full border-b border-slate-50 px-4 py-3 text-left transition",
                  active ? "bg-indigo-50/80" : "hover:bg-slate-50",
                )}
              >
                <div className="flex items-center gap-1.5">
                  {doc.docType === "knowledge" ? (
                    <FileText size={12} className="shrink-0 text-indigo-500" />
                  ) : (
                    <CalendarDays size={12} className="shrink-0 text-violet-500" />
                  )}
                  <span
                    className={cn(
                      "truncate text-xs font-medium",
                      active ? "text-indigo-700" : "text-slate-700",
                    )}
                  >
                    {doc.title}
                  </span>
                </div>
                <p className="mt-1 line-clamp-2 text-[10.5px] leading-4 text-slate-400">
                  {doc.snippet || doc.summary || doc.relPath}
                </p>
                <div className="mt-1 flex items-center justify-between text-[10px] text-slate-400">
                  <span className="truncate">
                    {parseTags(doc.tags).slice(0, 3).join(" · ") || "无标签"}
                  </span>
                  <span className="shrink-0">{doc.updatedAt.slice(5, 16)}</span>
                </div>
              </button>
            );
          })
        )}
      </div>
      <div className="border-t border-slate-100 px-4 py-2 text-[10px] text-slate-400">
        {searching
          ? "正在搜索正文…"
          : hasHits
            ? `命中 ${filtered.length} 篇 · 正文搜索`
            : `共 ${docsCount} 篇 · ${docType === "knowledge" ? "知识库" : "会议记录"}`}
      </div>
    </aside>
  );
}
