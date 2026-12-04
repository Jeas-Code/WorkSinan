import type { RefObject } from "react";
import {
  Columns2,
  Eye,
  History,
  ListChecks,
  Loader2,
  Pencil,
  Save,
  SquareArrowOutUpRight,
  Tag,
  Trash2,
} from "lucide-react";
import type { DocumentItem } from "../../lib/types";
import { cn } from "../../lib/utils";
import { MarkdownView } from "../Markdown";
import { SecondaryButton } from "../ui";

export type EditorMode = "split" | "edit" | "preview";

interface DocEditorPaneProps {
  doc: DocumentItem;
  content: string;
  onContentChange: (value: string) => void;
  dirty: boolean;
  saving: boolean;
  mode: EditorMode;
  onModeChange: (mode: EditorMode) => void;
  textareaRef: RefObject<HTMLTextAreaElement>;
  enableTodoExtract?: boolean;
  extracting: boolean;
  onExtractTodos: () => void;
  onSave: () => void;
  onRename: () => void;
  onEditTags: () => void;
  onShowVersions: () => void;
  onOpenExternal: () => void;
  onDelete: () => void;
}

export function DocEditorPane({
  doc,
  content,
  onContentChange,
  dirty,
  saving,
  mode,
  onModeChange,
  textareaRef,
  enableTodoExtract,
  extracting,
  onExtractTodos,
  onSave,
  onRename,
  onEditTags,
  onShowVersions,
  onOpenExternal,
  onDelete,
}: DocEditorPaneProps) {
  return (
    <section className="flex min-w-0 flex-1 flex-col bg-white">
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-100 px-6 py-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <h2 className="truncate text-sm font-semibold text-slate-900">
              {doc.title}
            </h2>
            {dirty ? (
              <span className="rounded-md bg-amber-50 px-1.5 py-0.5 text-[10px] text-amber-600 ring-1 ring-inset ring-amber-200">
                未保存
              </span>
            ) : null}
          </div>
          <p className="mt-0.5 truncate font-mono text-[10px] text-slate-400">
            {doc.relPath}
          </p>
        </div>
        <div className="flex items-center gap-1.5">
          {enableTodoExtract ? (
            <SecondaryButton onClick={onExtractTodos} disabled={extracting}>
              {extracting ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <ListChecks size={13} />
              )}
              提取待办
            </SecondaryButton>
          ) : null}
          <div className="flex items-center rounded-lg border border-slate-200 p-0.5">
            {(
              [
                ["edit", Pencil],
                ["split", Columns2],
                ["preview", Eye],
              ] as const
            ).map(([key, Icon]) => (
              <button
                key={key}
                onClick={() => onModeChange(key)}
                title={key === "edit" ? "编辑" : key === "split" ? "分屏" : "预览"}
                className={cn(
                  "rounded-md p-1.5 transition",
                  mode === key
                    ? "bg-slate-900 text-white"
                    : "text-slate-400 hover:bg-slate-100",
                )}
              >
                <Icon size={13} />
              </button>
            ))}
          </div>
          <SecondaryButton onClick={onSave} disabled={!dirty || saving}>
            {saving ? <Loader2 size={13} className="animate-spin" /> : <Save size={13} />}
            保存
          </SecondaryButton>
          <SecondaryButton onClick={onRename} title="重命名文档">
            <Pencil size={13} />
          </SecondaryButton>
          <SecondaryButton onClick={onEditTags} title="编辑标签">
            <Tag size={13} />
          </SecondaryButton>
          <SecondaryButton onClick={onShowVersions} title="历史版本">
            <History size={13} />
          </SecondaryButton>
          <SecondaryButton onClick={onOpenExternal} title="用系统默认编辑器打开">
            <SquareArrowOutUpRight size={13} />
          </SecondaryButton>
          <SecondaryButton onClick={onDelete} title="删除文档">
            <Trash2 size={13} />
          </SecondaryButton>
        </div>
      </div>

      <div
        className={cn(
          "grid min-h-0 flex-1",
          mode === "split" ? "grid-cols-2 divide-x divide-slate-100" : "grid-cols-1",
        )}
      >
        {mode !== "preview" ? (
          <textarea
            ref={textareaRef}
            value={content}
            onChange={(event) => onContentChange(event.target.value)}
            onKeyDown={(event) => {
              if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
                event.preventDefault();
                onSave();
              }
            }}
            spellCheck={false}
            className="h-full w-full resize-none border-0 bg-white px-6 py-5 font-mono text-[12.5px] leading-6 text-slate-700 outline-none"
          />
        ) : null}
        {mode !== "edit" ? (
          <div className="h-full overflow-y-auto px-7 py-5">
            <MarkdownView content={content} />
          </div>
        ) : null}
      </div>
    </section>
  );
}
