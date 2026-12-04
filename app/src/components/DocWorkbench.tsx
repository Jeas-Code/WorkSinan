import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  CalendarDays,
  CheckSquare,
  Eye,
  FileText,
  FileUp,
  FolderInput,
  History,
  ListChecks,
  Loader2,
  Columns2,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  SquareArrowOutUpRight,
  Tag,
  Trash2,
} from "lucide-react";
import { api } from "../lib/api";
import type {
  Bootstrap,
  DocumentHit,
  DocumentItem,
  DocumentVersion,
  ToastTone,
  TodoItem,
} from "../lib/types";
import { cn, errText, parseTags } from "../lib/utils";
import { MarkdownView } from "../components/Markdown";
import {
  EmptyState,
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  Toggle,
} from "../components/ui";

interface DocWorkbenchProps {
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
  docType: "knowledge" | "meeting";
  title: string;
  subtitle: string;
  newLabel: string;
  emptyTitle: string;
  emptyDescription: string;
  enableTodoExtract?: boolean;
}

type EditorMode = "split" | "edit" | "preview";

export default function DocWorkbench({
  bootstrap,
  notify,
  docType,
  title,
  subtitle,
  newLabel,
  emptyTitle,
  emptyDescription,
  enableTodoExtract,
}: DocWorkbenchProps) {
  const [docs, setDocs] = useState<DocumentItem[]>([]);
  const [selected, setSelected] = useState<DocumentItem | null>(null);
  const [content, setContent] = useState("");
  const [original, setOriginal] = useState("");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [query, setQuery] = useState("");
  const [tagFilter, setTagFilter] = useState("");
  const [hits, setHits] = useState<DocumentHit[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [mode, setMode] = useState<EditorMode>("split");
  const [showNew, setShowNew] = useState(false);
  const [newTitle, setNewTitle] = useState("");
  const [newTags, setNewTags] = useState("");
  const [creating, setCreating] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const [todos, setTodos] = useState<TodoItem[]>([]);
  const [todoChecked, setTodoChecked] = useState<number[]>([]);
  const [todoTool, setTodoTool] = useState(
    bootstrap.tools.find((tool) => tool.mode === "cli")?.key ?? "",
  );
  const [todoAutoRun, setTodoAutoRun] = useState(false);
  const [showTodos, setShowTodos] = useState(false);
  const [todoSubmitting, setTodoSubmitting] = useState(false);
  const [extracting, setExtracting] = useState(false);
  const [importing, setImporting] = useState<"" | "files" | "dir">("");

  const [showRename, setShowRename] = useState(false);
  const [showTags, setShowTags] = useState(false);
  const [showVersions, setShowVersions] = useState(false);

  const dirty = content !== original;

  const refreshList = useCallback(async () => {
    const data = await api.listDocuments(docType);
    setDocs(data);
    return data;
  }, [docType]);

  useEffect(() => {
    let active = true;
    refreshList()
      .then((data) => {
        if (!active) return;
        setSelected((prev) => prev ?? data[0] ?? null);
      })
      .catch((error) => notify(errText(error), "error"))
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [refreshList, notify]);

  useEffect(() => {
    const unlisten = listen("documents-changed", () => {
      void refreshList().catch(() => undefined);
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [refreshList]);

  // 只依赖路径：保存后 selected 对象会换新，但正文不需要重新拉取
  const selectedRelPath = selected?.relPath;
  useEffect(() => {
    if (!selectedRelPath) {
      setContent("");
      setOriginal("");
      return;
    }
    let active = true;
    api
      .readDocumentContent(selectedRelPath)
      .then((text) => {
        if (!active) return;
        setContent(text);
        setOriginal(text);
      })
      .catch((error) => notify(errText(error), "error"));
    return () => {
      active = false;
    };
  }, [selectedRelPath, notify]);

  const allTags = useMemo(() => {
    const map = new Map<string, number>();
    for (const doc of docs) {
      for (const tag of parseTags(doc.tags)) {
        map.set(tag, (map.get(tag) ?? 0) + 1);
      }
    }
    return Array.from(map.entries()).sort((a, b) => b[1] - a[1]);
  }, [docs]);

  useEffect(() => {
    const keyword = query.trim();
    if (!keyword) {
      setHits(null);
      setSearching(false);
      return;
    }
    let active = true;
    const timer = window.setTimeout(() => {
      setSearching(true);
      api
        .searchDocuments(keyword, docType)
        .then((list) => {
          if (active) setHits(list);
        })
        .catch(() => {
          if (active) setHits([]);
        })
        .finally(() => {
          if (active) setSearching(false);
        });
    }, 250);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [query, docType]);

  const filtered = useMemo(() => {
    const source: Array<DocumentItem & { snippet?: string }> = hits ?? docs;
    return source.filter((doc) => {
      if (tagFilter && !parseTags(doc.tags).includes(tagFilter)) return false;
      return true;
    });
  }, [docs, hits, tagFilter]);

  const openDoc = (doc: DocumentItem) => {
    if (doc.relPath === selected?.relPath) return;
    if (dirty && !window.confirm("当前文档有未保存的修改，确定切换吗？")) return;
    setSelected(doc);
  };

  const save = async () => {
    if (!selected || !dirty) return;
    setSaving(true);
    try {
      const updated = await api.saveDocument(selected.relPath, content);
      setOriginal(content);
      setSelected(updated);
      setDocs((prev) =>
        prev.map((doc) => (doc.relPath === updated.relPath ? updated : doc)),
      );
      notify("文档已保存", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!selected) return;
    if (!window.confirm(`确定删除「${selected.title}」吗？文件会从磁盘移除。`)) return;
    try {
      await api.deleteDocument(selected.relPath);
      setSelected(null);
      const data = await refreshList();
      setSelected(data[0] ?? null);
      notify("文档已删除", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleCreate = async () => {
    if (!newTitle.trim()) {
      notify("请填写文档标题", "error");
      return;
    }
    setCreating(true);
    try {
      const tags = newTags
        .split(/[,，]/)
        .map((tag) => tag.trim())
        .filter(Boolean);
      const doc = await api.createDocument(docType, newTitle.trim(), tags);
      await refreshList();
      setSelected(doc);
      setShowNew(false);
      setNewTitle("");
      setNewTags("");
      notify(`${newLabel}已创建`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setCreating(false);
    }
  };

  const rescan = async () => {
    try {
      await api.rescanDocuments();
      await refreshList();
      notify("已重新扫描磁盘文档", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  /** 导入结果统一提示：成功数量 + 前几条跳过原因，避免用户以为文件悄悄丢了 */
  const runImport = async (paths: string[], kind: "files" | "dir") => {
    if (paths.length === 0) return;
    setImporting(kind);
    try {
      const result = await api.importDocuments(docType, paths);
      const data = await refreshList();
      if (result.imported.length > 0) {
        const first = data.find((doc) => doc.relPath === result.imported[0].relPath);
        if (first) setSelected(first);
      }
      const skipped = result.skipped
        .slice(0, 3)
        .map((item) => `${item.path.split(/[\\/]/).pop() ?? item.path}：${item.reason}`);
      if (result.imported.length === 0) {
        notify(`没有导入任何文档${skipped.length ? `：${skipped.join("；")}` : ""}`, "error");
        return;
      }
      const skipNote =
        result.skipped.length > 0
          ? `，跳过 ${result.skipped.length} 个（${skipped[0]}）`
          : "";
      notify(`已导入 ${result.imported.length} 篇文档${skipNote}`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setImporting("");
    }
  };

  const importFiles = async () => {
    try {
      const picked = await openDialog({
        multiple: true,
        title: docType === "knowledge" ? "选择要导入知识库的文件" : "选择要导入会议中心的文件",
        filters: [
          {
            name: "文档",
            extensions: ["md", "markdown", "txt", "csv", "docx", "xlsx"],
          },
        ],
      });
      if (!picked) return;
      await runImport(Array.isArray(picked) ? picked : [picked], "files");
    } catch (error) {
      notify(`选择文件失败：${errText(error)}`, "error");
    }
  };

  const importDir = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择要批量导入的本地目录（含子目录）",
      });
      if (typeof picked !== "string") return;
      await runImport([picked], "dir");
    } catch (error) {
      notify(`选择目录失败：${errText(error)}`, "error");
    }
  };

  const handleRename = async (nextTitle: string) => {
    if (!selected) return;
    const clean = nextTitle.trim();
    if (!clean) {
      notify("标题不能为空", "error");
      throw new Error("标题不能为空");
    }
    if (clean === selected.title) {
      setShowRename(false);
      return;
    }
    // 重命名会重写文件并重新读取正文，未保存的编辑会被覆盖，必须先确认
    if (dirty && !window.confirm("当前文档有未保存的修改，重命名后这些修改会丢失，确定继续吗？")) {
      setShowRename(false);
      return;
    }
    const updated = await api.renameDocument(selected.relPath, clean);
    const list = await refreshList();
    // 重命名后 relPath 会变，按新路径重新选中，避免编辑器继续指向旧文件
    setSelected(list.find((doc) => doc.relPath === updated.relPath) ?? updated);
    setShowRename(false);
    notify("文档已重命名", "success");
  };

  const handleSaveTags = async (tags: string[]) => {
    if (!selected) return;
    // 标签写的是磁盘上的 frontmatter，未保存的正文修改不会被带上，先落盘再改标签
    if (dirty) {
      await save();
    }
    const updated = await api.updateDocumentTags(selected.relPath, tags);
    setSelected(updated);
    setDocs((prev) =>
      prev.map((doc) => (doc.relPath === updated.relPath ? updated : doc)),
    );
    setShowTags(false);
    notify("标签已更新", "success");
  };

  const handleRestore = async (version: DocumentVersion) => {
    if (!selected) return;
    if (
      dirty &&
      !window.confirm("当前文档有未保存的修改，恢复历史版本会覆盖编辑区内容，确定继续吗？")
    ) {
      return;
    }
    const updated = await api.restoreDocumentVersion(selected.relPath, version.id);
    const text = await api.readDocumentContent(updated.relPath);
    setContent(text);
    setOriginal(text);
    setSelected(updated);
    setShowVersions(false);
    notify(`已恢复到 ${version.createdAt} 的版本`, "success");
  };

  const extractTodos = async () => {
    if (!selected) return;
    setExtracting(true);
    try {
      let selectedText: string | undefined;
      const el = textareaRef.current;
      if (el && el.selectionStart !== el.selectionEnd) {
        selectedText = content.slice(el.selectionStart, el.selectionEnd);
      }
      const items = await api.extractTodos(selected.relPath, selectedText);
      if (items.length === 0) {
        notify("没有识别到 `- [ ]` 形式的待办项", "info");
        return;
      }
      setTodos(items);
      setTodoChecked(items.map((_, index) => index));
      setShowTodos(true);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setExtracting(false);
    }
  };

  const createTasksFromTodos = async () => {
    if (!selected) return;
    const chosen = todos.filter((_, index) => todoChecked.includes(index));
    if (chosen.length === 0) {
      notify("请至少勾选一条待办", "error");
      return;
    }
    setTodoSubmitting(true);
    try {
      const created = await api.createTasksFromTodos(
        chosen.map((item) => ({
          title: item.text,
          description: `来自会议《${selected.title}》第 ${item.line} 行的待办项`,
          contextDocIds: [selected.id],
          assignedTool: todoTool || null,
          autoRun: todoAutoRun,
        })),
      );
      notify(`已创建 ${created.length} 个任务，已挂载当前会议作为上下文`, "success");
      setShowTodos(false);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setTodoSubmitting(false);
    }
  };

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-start justify-between gap-4 border-b border-slate-200 bg-white/85 px-8 py-6 backdrop-blur">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-slate-900">{title}</h1>
          <p className="mt-1 text-xs text-slate-500">{subtitle}</p>
        </div>
        <div className="flex items-center gap-2">
          <SecondaryButton
            onClick={() => void importFiles()}
            disabled={importing !== ""}
            title="批量导入 md / txt / CSV / Word / Excel 文件"
          >
            {importing === "files" ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <FileUp size={14} />
            )}{" "}
            导入文件
          </SecondaryButton>
          <SecondaryButton
            onClick={() => void importDir()}
            disabled={importing !== ""}
            title="选择本地目录，递归导入其中的文档"
          >
            {importing === "dir" ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <FolderInput size={14} />
            )}{" "}
            导入目录
          </SecondaryButton>
          <SecondaryButton onClick={() => void rescan()} title="重新扫描磁盘文档">
            <RefreshCw size={14} /> 同步
          </SecondaryButton>
          <PrimaryButton onClick={() => setShowNew(true)}>
            <Plus size={15} /> {newLabel}
          </PrimaryButton>
        </div>
      </header>

      <div className="flex min-h-0 flex-1">
        <aside className="flex w-72 shrink-0 flex-col border-r border-slate-200 bg-white">
          <div className="space-y-2 border-b border-slate-100 px-4 py-4">
            <div className="relative">
              <Search
                size={14}
                className="pointer-events-none absolute left-3 top-2.5 text-slate-400"
              />
              <input
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder="搜索标题、正文与标签…"
                className={cn(inputClass, "pl-8 py-1.5 text-xs")}
              />
            </div>
            {allTags.length > 0 ? (
              <div className="flex flex-wrap gap-1">
                <button
                  onClick={() => setTagFilter("")}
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
                    onClick={() => setTagFilter(tagFilter === tag ? "" : tag)}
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
                const active = selected?.relPath === doc.relPath;
                return (
                  <button
                    key={doc.id}
                    onClick={() => openDoc(doc)}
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
                      {("snippet" in doc && doc.snippet) || doc.summary || doc.relPath}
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
              : hits
                ? `命中 ${filtered.length} 篇 · 正文搜索`
                : `共 ${docs.length} 篇 · ${docType === "knowledge" ? "知识库" : "会议记录"}`}
          </div>
        </aside>

        {selected ? (
          <section className="flex min-w-0 flex-1 flex-col bg-white">
            <div className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-100 px-6 py-3">
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <h2 className="truncate text-sm font-semibold text-slate-900">
                    {selected.title}
                  </h2>
                  {dirty ? (
                    <span className="rounded-md bg-amber-50 px-1.5 py-0.5 text-[10px] text-amber-600 ring-1 ring-inset ring-amber-200">
                      未保存
                    </span>
                  ) : null}
                </div>
                <p className="mt-0.5 truncate font-mono text-[10px] text-slate-400">
                  {selected.relPath}
                </p>
              </div>
              <div className="flex items-center gap-1.5">
                {enableTodoExtract ? (
                  <SecondaryButton onClick={() => void extractTodos()} disabled={extracting}>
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
                      onClick={() => setMode(key)}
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
                <SecondaryButton onClick={() => void save()} disabled={!dirty || saving}>
                  {saving ? <Loader2 size={13} className="animate-spin" /> : <Save size={13} />}
                  保存
                </SecondaryButton>
                <SecondaryButton onClick={() => setShowRename(true)} title="重命名文档">
                  <Pencil size={13} />
                </SecondaryButton>
                <SecondaryButton onClick={() => setShowTags(true)} title="编辑标签">
                  <Tag size={13} />
                </SecondaryButton>
                <SecondaryButton onClick={() => setShowVersions(true)} title="历史版本">
                  <History size={13} />
                </SecondaryButton>
                <SecondaryButton
                  onClick={() =>
                    api.openDocument(selected.relPath).catch((error) =>
                      notify(errText(error), "error"),
                    )
                  }
                  title="用系统默认编辑器打开"
                >
                  <SquareArrowOutUpRight size={13} />
                </SecondaryButton>
                <SecondaryButton onClick={() => void handleDelete()} title="删除文档">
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
                  onChange={(event) => setContent(event.target.value)}
                  onKeyDown={(event) => {
                    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
                      event.preventDefault();
                      void save();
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
        ) : (
          <div className="flex flex-1 items-center justify-center p-8">
            <EmptyState
              icon={docType === "knowledge" ? <FileText size={22} /> : <CalendarDays size={22} />}
              title={emptyTitle}
              description={emptyDescription}
              action={
                <PrimaryButton onClick={() => setShowNew(true)}>
                  <Plus size={15} /> {newLabel}
                </PrimaryButton>
              }
            />
          </div>
        )}
      </div>

      <Modal
        open={showNew}
        onClose={() => setShowNew(false)}
        title={newLabel}
        description="文档会以纯 Markdown + YAML Frontmatter 保存到工作区"
        footer={
          <>
            <SecondaryButton onClick={() => setShowNew(false)}>取消</SecondaryButton>
            <PrimaryButton onClick={() => void handleCreate()} disabled={creating}>
              {creating ? <Loader2 size={13} className="animate-spin" /> : <Plus size={13} />}
              创建
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-4">
          <Field label="标题">
            <input
              autoFocus
              value={newTitle}
              onChange={(event) => setNewTitle(event.target.value)}
              placeholder="例如：2026-12-04 需求评审会"
              className={inputClass}
            />
          </Field>
          <Field label="标签" hint="使用逗号分隔">
            <input
              value={newTags}
              onChange={(event) => setNewTags(event.target.value)}
              placeholder="会议, 需求, WorkSinan"
              className={inputClass}
            />
          </Field>
        </div>
      </Modal>

      <Modal
        open={showTodos}
        onClose={() => setShowTodos(false)}
        title="提取会议待办"
        description="勾选需要转为任务的待办项，会议文件会自动挂载为上下文"
        footer={
          <>
            <SecondaryButton onClick={() => setShowTodos(false)}>取消</SecondaryButton>
            <PrimaryButton
              onClick={() => void createTasksFromTodos()}
              disabled={todoSubmitting || todoChecked.length === 0}
            >
              {todoSubmitting ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <CheckSquare size={13} />
              )}
              创建 {todoChecked.length} 个任务
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-4">
          <div className="max-h-64 space-y-1.5 overflow-y-auto rounded-xl border border-slate-200 p-2">
            {todos.map((item, index) => {
              const checked = todoChecked.includes(index);
              return (
                <label
                  key={`${item.line}-${index}`}
                  className={cn(
                    "flex cursor-pointer items-start gap-2.5 rounded-lg px-2.5 py-2 transition",
                    checked ? "bg-indigo-50/70" : "hover:bg-slate-50",
                  )}
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    onChange={() =>
                      setTodoChecked((prev) =>
                        prev.includes(index)
                          ? prev.filter((i) => i !== index)
                          : [...prev, index],
                      )
                    }
                    className="mt-0.5 accent-indigo-600"
                  />
                  <span className="flex-1 text-xs leading-5 text-slate-700">{item.text}</span>
                  <span className="text-[10px] text-slate-400">L{item.line}</span>
                </label>
              );
            })}
          </div>
          <div className="grid grid-cols-2 gap-4">
            <Field label="执行工具">
              <select
                value={todoTool}
                onChange={(event) => setTodoTool(event.target.value)}
                className={inputClass}
              >
                <option value="">暂不分配</option>
                <optgroup label="CLI（后台自动执行）">
                  {bootstrap.tools
                    .filter((tool) => tool.mode === "cli")
                    .map((tool) => (
                      <option key={tool.key} value={tool.key}>
                        {tool.name}
                      </option>
                    ))}
                </optgroup>
                <optgroup label="桌面客户端">
                  {bootstrap.tools
                    .filter((tool) => tool.mode === "desktop")
                    .map((tool) => (
                      <option key={tool.key} value={tool.key}>
                        {tool.name}
                      </option>
                    ))}
                </optgroup>
              </select>
            </Field>
            <div className="flex items-end pb-2">
              <Toggle
                checked={todoAutoRun}
                onChange={setTodoAutoRun}
                label="允许主动巡检自动执行"
              />
            </div>
          </div>
        </div>
      </Modal>

      {showRename ? (
        <RenameModal
          currentTitle={selected?.title ?? ""}
          onClose={() => setShowRename(false)}
          onSubmit={handleRename}
          notify={notify}
        />
      ) : null}

      {showTags && selected ? (
        <TagsModal
          current={parseTags(selected.tags)}
          onClose={() => setShowTags(false)}
          onSubmit={handleSaveTags}
          notify={notify}
        />
      ) : null}

      {showVersions && selected ? (
        <VersionsModal
          relPath={selected.relPath}
          onClose={() => setShowVersions(false)}
          onRestore={handleRestore}
          notify={notify}
        />
      ) : null}
    </div>
  );
}

function RenameModal({
  currentTitle,
  onClose,
  onSubmit,
  notify,
}: {
  currentTitle: string;
  onClose: () => void;
  onSubmit: (title: string) => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [title, setTitle] = useState(currentTitle);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    try {
      await onSubmit(title);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      open
      onClose={onClose}
      title="重命名文档"
      description="会同步修改文件名与正文 frontmatter 中的 title；标题重复时自动追加序号，不会覆盖已有文档。"
      width="max-w-md"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          <PrimaryButton onClick={() => void submit()} disabled={busy}>
            {busy ? <Loader2 size={13} className="animate-spin" /> : null}
            保存
          </PrimaryButton>
        </>
      }
    >
      <Field label="新标题">
        <input
          value={title}
          onChange={(event) => setTitle(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") void submit();
          }}
          className={inputClass}
          autoFocus
        />
      </Field>
    </Modal>
  );
}

function TagsModal({
  current,
  onClose,
  onSubmit,
  notify,
}: {
  current: string[];
  onClose: () => void;
  onSubmit: (tags: string[]) => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [text, setText] = useState(current.join(", "));
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    const tags = text
      .split(/[,，]/)
      .map((tag) => tag.trim())
      .filter(Boolean);
    setBusy(true);
    try {
      await onSubmit(tags);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      open
      onClose={onClose}
      title="编辑标签"
      description="标签保存在文档的 YAML Frontmatter 中，可用于知识库筛选。"
      width="max-w-md"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          <PrimaryButton onClick={() => void submit()} disabled={busy}>
            {busy ? <Loader2 size={13} className="animate-spin" /> : null}
            保存
          </PrimaryButton>
        </>
      }
    >
      <Field label="标签" hint="使用逗号分隔；留空表示移除全部标签">
        <input
          value={text}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") void submit();
          }}
          placeholder="例如：需求, 复盘, WorkSinan"
          className={inputClass}
          autoFocus
        />
      </Field>
    </Modal>
  );
}

function VersionsModal({
  relPath,
  onClose,
  onRestore,
  notify,
}: {
  relPath: string;
  onClose: () => void;
  onRestore: (version: DocumentVersion) => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [versions, setVersions] = useState<DocumentVersion[] | null>(null);
  const [preview, setPreview] = useState<{ id: number; text: string } | null>(null);
  const [restoring, setRestoring] = useState(0);

  useEffect(() => {
    let active = true;
    api
      .listDocumentVersions(relPath)
      .then((list) => {
        if (active) setVersions(list);
      })
      .catch((error) => {
        if (active) {
          setVersions([]);
          notify(errText(error), "error");
        }
      });
    return () => {
      active = false;
    };
  }, [relPath, notify]);

  const openPreview = async (version: DocumentVersion) => {
    if (preview?.id === version.id) {
      setPreview(null);
      return;
    }
    try {
      const text = await api.readDocumentVersion(version.id);
      setPreview({ id: version.id, text });
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const restore = async (version: DocumentVersion) => {
    if (!window.confirm(`确定恢复到 ${version.createdAt} 的版本吗？当前内容会先存为一份历史。`))
      return;
    setRestoring(version.id);
    try {
      await onRestore(version);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setRestoring(0);
    }
  };

  return (
    <Modal
      open
      onClose={onClose}
      title="历史版本"
      description="每次保存前都会留存一份快照，最多保留最近 20 份。恢复时当前内容同样会被留存，可随时回退。"
      width="max-w-2xl"
      footer={<SecondaryButton onClick={onClose}>关闭</SecondaryButton>}
    >
      {versions === null ? (
        <div className="flex justify-center py-8 text-slate-400">
          <Loader2 className="animate-spin" />
        </div>
      ) : versions.length === 0 ? (
        <p className="py-8 text-center text-xs text-slate-400">
          还没有历史版本。首次保存修改后才会产生快照。
        </p>
      ) : (
        <div className="max-h-[50vh] space-y-2 overflow-y-auto">
          {versions.map((version) => (
            <div key={version.id} className="rounded-xl border border-slate-200 p-3">
              <div className="flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <p className="text-xs font-medium text-slate-700">{version.createdAt}</p>
                  <p className="mt-0.5 text-[11px] text-slate-400">
                    {version.size} 字符 · {version.preview || "（空文档）"}
                  </p>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <SecondaryButton onClick={() => void openPreview(version)}>
                    {preview?.id === version.id ? "收起" : "预览"}
                  </SecondaryButton>
                  <SecondaryButton
                    onClick={() => void restore(version)}
                    disabled={restoring === version.id}
                  >
                    {restoring === version.id ? (
                      <Loader2 size={13} className="animate-spin" />
                    ) : (
                      <RotateCcw size={13} />
                    )}
                    恢复
                  </SecondaryButton>
                </div>
              </div>
              {preview?.id === version.id ? (
                <pre className="mt-2 max-h-56 overflow-auto rounded-lg bg-slate-50 p-3 font-mono text-[11px] leading-5 text-slate-600">
                  {preview.text}
                </pre>
              ) : null}
            </div>
          ))}
        </div>
      )}
    </Modal>
  );
}
