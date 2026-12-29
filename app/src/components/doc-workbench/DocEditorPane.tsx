import { useDeferredValue, useState } from "react";
import type {
  ClipboardEvent as ReactClipboardEvent,
  DragEvent as ReactDragEvent,
  RefObject,
} from "react";
import {
  Columns2,
  Eye,
  FolderArchive,
  History,
  ListChecks,
  Loader2,
  Pencil,
  Save,
  ScanText,
  Sparkles,
  SquareArrowOutUpRight,
  Tag,
  Trash2,
} from "lucide-react";
import { api } from "../../lib/api";
import type { DocumentItem, ToastTone } from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import { readFileAsDataUrl } from "../../views/tasks/helpers";
import { MarkdownView } from "../Markdown";
import { SecondaryButton } from "../ui";

export type EditorMode = "split" | "edit" | "preview";

interface DocEditorPaneProps {
  doc: DocumentItem;
  docType: "knowledge" | "meeting";
  content: string;
  onContentChange: (value: string) => void;
  dirty: boolean;
  draftStatus?: string;
  saving: boolean;
  mode: EditorMode;
  onModeChange: (mode: EditorMode) => void;
  textareaRef: RefObject<HTMLTextAreaElement>;
  enableTodoExtract?: boolean;
  extracting: boolean;
  onExtractTodos: () => void;
  distilling?: boolean;
  onDistillMeeting?: () => void;
  ocring?: boolean;
  onOcrDoc?: () => void;
  extractingArchive?: boolean;
  onExtractArchive?: () => void;
  onSave: () => void;
  onRename: () => void;
  onEditTags: () => void;
  onShowVersions: () => void;
  onOpenExternal: () => void;
  onDelete: () => void;
  notify: (message: string, tone?: ToastTone) => void;
}

export function DocEditorPane({
  doc,
  docType,
  content,
  onContentChange,
  dirty,
  draftStatus,
  saving,
  mode,
  onModeChange,
  textareaRef,
  enableTodoExtract,
  extracting,
  onExtractTodos,
  distilling,
  onDistillMeeting,
  ocring,
  onOcrDoc,
  extractingArchive,
  onExtractArchive,
  onSave,
  onRename,
  onEditTags,
  onShowVersions,
  onOpenExternal,
  onDelete,
  notify,
}: DocEditorPaneProps) {
  const [dragActive, setDragActive] = useState(false);
  const deferredContent = useDeferredValue(content);

  const insertSnippetsAtCursor = (snippets: string[]) => {
    if (snippets.length === 0) return;
    const block = snippets.join("\n\n");
    const el = textareaRef.current;
    if (!el) {
      onContentChange(`${content}${content.endsWith("\n") ? "" : "\n"}${block}\n`);
      return;
    }
    const start = el.selectionStart ?? content.length;
    const end = el.selectionEnd ?? content.length;
    const before = content.slice(0, start);
    const after = content.slice(end);
    const prefix = before && !before.endsWith("\n") ? "\n" : "";
    const suffix = after && !after.startsWith("\n") ? "\n" : "";
    onContentChange(`${before}${prefix}${block}${suffix}${after}`);
  };

  const handleBrowserFiles = async (files: File[]) => {
    if (files.length === 0) return;
    const snippets: string[] = [];
    for (let i = 0; i < files.length; i += 1) {
      const file = files[i];
      if (file.size > 50 * 1024 * 1024) {
        notify(`「${file.name}」超过 50MB，请通过右上角「导入文件」导入大文件`, "error");
        continue;
      }
      try {
        const dataUrl = await readFileAsDataUrl(file);
        const snippet = await api.saveDocPastedAsset(docType, {
          name: file.name || `粘贴的图片-${i + 1}.png`,
          dataBase64: dataUrl,
        });
        snippets.push(snippet);
      } catch (error) {
        notify(`插入「${file.name}」失败：${errText(error)}`, "error");
      }
    }
    if (snippets.length > 0) {
      insertSnippetsAtCursor(snippets);
      notify(`已插入 ${snippets.length} 个资源（按 Cmd/Ctrl+S 保存生效）`, "success");
    }
  };

  const handlePaste = (event: ReactClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(event.clipboardData?.files ?? []);
    if (files.length === 0) return;
    event.preventDefault();
    void handleBrowserFiles(files);
  };

  const handleDrop = (event: ReactDragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragActive(false);
    const files = Array.from(event.dataTransfer?.files ?? []);
    if (files.length > 0) void handleBrowserFiles(files);
  };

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
                {draftStatus || "未保存"}
              </span>
            ) : null}
          </div>
          <p className="mt-0.5 truncate font-mono text-[10px] text-slate-400">
            {doc.relPath}
          </p>
        </div>
        <div className="flex items-center gap-1.5">
          {enableTodoExtract && onDistillMeeting ? (
            <SecondaryButton
              onClick={onDistillMeeting}
              disabled={distilling}
              title="AI / 规则双引擎提炼会议核心结论、关键决策、风险与行动项"
            >
              {distilling ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <Sparkles size={13} className="text-indigo-500" />
              )}
              智能提炼
            </SecondaryButton>
          ) : null}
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
          {onExtractArchive && /worksinan-asset:\/\/[^\s)>"']+\.zip\b/i.test(content) ? (
            <SecondaryButton
              onClick={onExtractArchive}
              disabled={extractingArchive}
              title="将此压缩包内的受支持文件自动解压并去重导入为独立文档"
            >
              {extractingArchive ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <FolderArchive size={13} className="text-indigo-600" />
              )}
              解压入库
            </SecondaryButton>
          ) : null}
          {onOcrDoc && content.includes("worksinan-asset://") ? (
            <SecondaryButton
              onClick={onOcrDoc}
              disabled={ocring}
              title="使用本地 Tesseract 或云端视觉模型识别图片/扫描件中的文字并写入全文检索"
            >
              {ocring ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <ScanText size={13} className="text-emerald-600" />
              )}
              OCR 识字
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
          <div
            className="relative h-full w-full"
            onDragOver={(e) => {
              e.preventDefault();
              setDragActive(true);
            }}
            onDragLeave={() => setDragActive(false)}
            onDrop={handleDrop}
          >
            {dragActive ? (
              <div className="pointer-events-none absolute inset-3 z-20 flex items-center justify-center rounded-xl border-2 border-dashed border-indigo-400 bg-indigo-50/90 text-xs font-medium text-indigo-700">
                松手即可插入图片、音视频或压缩包到当前文档
              </div>
            ) : null}
            <textarea
              ref={textareaRef}
              value={content}
              readOnly={saving}
              onChange={(event) => onContentChange(event.target.value)}
              onPaste={handlePaste}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
                if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
                  event.preventDefault();
                  onSave();
                }
              }}
              spellCheck={false}
              placeholder="支持 Markdown 编写，也可直接粘贴截图（Cmd/Ctrl+V）或拖拽图片/视频/文件到此处…"
              className="h-full w-full resize-none border-0 bg-white px-6 py-5 font-mono text-[12.5px] leading-6 text-slate-700 outline-none"
            />
          </div>
        ) : null}
        {mode !== "edit" ? (
          <div className="h-full overflow-y-auto px-7 py-5">
            <MarkdownView content={deferredContent} />
          </div>
        ) : null}
      </div>
    </section>
  );
}
