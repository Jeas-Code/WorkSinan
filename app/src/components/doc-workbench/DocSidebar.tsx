import { useEffect, useMemo, useRef, useState } from "react";
import { CalendarDays, FileText, Loader2, Search } from "lucide-react";
import type { DocumentItem } from "../../lib/types";
import { cn, parseTags } from "../../lib/utils";
import { inputClass } from "../ui";

const ITEM_HEIGHT = 96;
const OVERSCAN = 6;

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
  initialScrollTop?: number;
  onScrollTopChange?: (scrollTop: number) => void;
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
  initialScrollTop = 0,
  onScrollTopChange,
  onSelect,
}: DocSidebarProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(initialScrollTop);
  const [viewportHeight, setViewportHeight] = useState(600);
  const restoredScrollRef = useRef(false);

  // 恢复上次离开时的滚动位置
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || restoredScrollRef.current) return;
    if (initialScrollTop > 0 && filtered.length > 0) {
      el.scrollTop = initialScrollTop;
      setScrollTop(initialScrollTop);
      restoredScrollRef.current = true;
    }
  }, [initialScrollTop, filtered.length]);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const updateHeight = () => {
      if (el.clientHeight > 0) setViewportHeight(el.clientHeight);
    };
    updateHeight();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(updateHeight);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const totalHeight = filtered.length * ITEM_HEIGHT;
  const startIndex = Math.max(0, Math.floor(scrollTop / ITEM_HEIGHT) - OVERSCAN);
  const visibleCount = Math.ceil(viewportHeight / ITEM_HEIGHT) + OVERSCAN * 2;
  const endIndex = Math.min(filtered.length, startIndex + visibleCount);

  const visibleItems = useMemo(
    () => filtered.slice(startIndex, endIndex),
    [filtered, startIndex, endIndex],
  );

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

      <div
        ref={scrollRef}
        onScroll={(event) => {
          const nextTop = event.currentTarget.scrollTop;
          setScrollTop(nextTop);
          onScrollTopChange?.(nextTop);
        }}
        className="flex-1 overflow-y-auto"
      >
        {loading ? (
          <div className="flex justify-center py-10 text-slate-400">
            <Loader2 className="animate-spin" size={18} />
          </div>
        ) : filtered.length === 0 ? (
          <p className="px-4 py-8 text-center text-xs text-slate-400">暂无匹配文档</p>
        ) : (
          <div style={{ height: totalHeight, position: "relative" }}>
            <div
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                right: 0,
                transform: `translateY(${startIndex * ITEM_HEIGHT}px)`,
              }}
            >
              {visibleItems.map((doc) => {
                const active = selectedRelPath === doc.relPath;
                const tagText = parseTags(doc.tags).slice(0, 3).join(" · ") || "无标签";
                return (
                  <button
                    key={doc.id}
                    onClick={() => onSelect(doc)}
                    style={{ height: ITEM_HEIGHT }}
                    className={cn(
                      "flex w-full flex-col justify-between border-b border-slate-50 px-4 py-3 text-left transition",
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
                    <p className="mt-1 line-clamp-2 h-8 text-[10.5px] leading-4 text-slate-400">
                      {doc.snippet || doc.summary || doc.relPath}
                    </p>
                    <div className="mt-1 flex items-center justify-between text-[10px] text-slate-400">
                      <span className="truncate">{tagText}</span>
                      <span className="shrink-0">{doc.updatedAt.slice(5, 16)}</span>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>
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
