import { KnowledgeHealth } from "./doc-workbench/KnowledgeHealth";
import { knowledge } from "../lib/knowledge";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  CalendarDays,
  CopyCheck,
  FileText,
  FileUp,
  FolderInput,
  Loader2,
  MessageSquareQuote,
  Plus,
  RefreshCw,
} from "lucide-react";
import { api } from "../lib/api";
import { projectsApi } from "../lib/projects";
import { useSavedDraft } from "../lib/useSavedDraft";
import { checkCompleted, linkFor, selectTodos, type LinkedTodo } from "../lib/meetingTodos";
import {
  getCachedDocContent,
  getDocTabCache,
  patchDocTabView,
  removeDocFromCache,
  setCachedDocContent,
  setDocTabList,
  upsertDocInCache,
} from "../lib/docCache";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  Bootstrap,
  DocumentHit,
  DocumentItem,
  DocumentVersion,
  DuplicateScanResult,
  ImportProgress,
  MeetingDistillResult,
  ToastTone,
  TodoItem,
} from "../lib/types";
import { errText, parseTags } from "../lib/utils";
import { EmptyState, Modal, PrimaryButton, SecondaryButton } from "./ui";
import { useConfirm } from "../lib/confirm";
import {
  CreateDocModal,
  DeduplicateModal,
  DistillMeetingModal,
  ExtractTodosModal,
  RenameModal,
  TagsModal,
  VersionsModal,
} from "./doc-workbench/DocModals";
import { DocSidebar } from "./doc-workbench/DocSidebar";
import { DocEditorPane } from "./doc-workbench/DocEditorPane";
import type { EditorMode } from "./doc-workbench/DocEditorPane";
import { KnowledgeQaDrawer } from "./doc-workbench/KnowledgeQaDrawer";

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
  const confirm = useConfirm();
  const initialCache = getDocTabCache(docType);
  const initialSelected =
    (initialCache.selectedRelPath
      ? initialCache.docs.find((d) => d.relPath === initialCache.selectedRelPath)
      : null) ??
    initialCache.docs[0] ??
    null;
  const initialCachedText = initialSelected
    ? (getCachedDocContent(initialSelected.relPath, initialSelected.updatedAt) ?? "")
    : "";

  const [docs, setDocs] = useState<DocumentItem[]>(() => initialCache.docs);
  const [selected, setSelected] = useState<DocumentItem | null>(() => initialSelected);
  const [content, setContent] = useState(() => initialCachedText);
  const [original, setOriginal] = useState(() => initialCachedText);
  const [loading, setLoading] = useState(() => !initialCache.loaded);
  const [saving, setSaving] = useState(false);
  const [query, setQuery] = useState(() => initialCache.query);
  const [tagFilter, setTagFilter] = useState(() => initialCache.tagFilter);
  const [citation,setCitation]=useState<{title:string;body:string;line:number}>();
  const [showQaDrawer, setShowQaDrawer] = useState(false);
  const [hits, setHits] = useState<DocumentHit[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [mode, setMode] = useState<EditorMode>(() => initialCache.mode);
  const [showNew, setShowNew] = useState(false);
  const [newTitle, setNewTitle] = useState("");
  const [newTags, setNewTags] = useState("");
  const [creating, setCreating] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const [links, setLinks] = useState<LinkedTodo[]>([]);
  const [loadedPath, setLoadedPath] = useState("");
  const [readFailure, setReadFailure] = useState("");
  const [retry, setRetry] = useState(0);
  const [conflict, setConflict] = useState<{ local: string; disk: string } | null>(null);
  const [todos, setTodos] = useState<TodoItem[]>([]);
  const [todoChecked, setTodoChecked] = useState<number[]>([]);
  const [todoTool, setTodoTool] = useState(
    bootstrap.tools.find((tool) => tool.mode === "cli")?.key ?? "",
  );
  const [todoAutoRun, setTodoAutoRun] = useState(false);
  const [showTodos, setShowTodos] = useState(false);
  const [todoSubmitting, setTodoSubmitting] = useState(false);
  const [extracting, setExtracting] = useState(false);
  const [distilling, setDistilling] = useState(false);
  const [ocring, setOcring] = useState(false);
  const [extractingArchive, setExtractingArchive] = useState(false);
  const [distillResult, setDistillResult] = useState<MeetingDistillResult | null>(null);
  const [showDistill, setShowDistill] = useState(false);
  const [importing, setImporting] = useState<"" | "files" | "dir">("");
  const [importProgress, setImportProgress] = useState<ImportProgress | null>(null);
  const [cancellingImport, setCancellingImport] = useState(false);
  const activeImportJobRef = useRef<string | null>(null);
  const [scanningDedup, setScanningDedup] = useState(false);
  const [dedupScan, setDedupScan] = useState<DuplicateScanResult | null>(null);
  const [showDedup, setShowDedup] = useState(false);
  const [cleaningDedup, setCleaningDedup] = useState(false);

  const [showRename, setShowRename] = useState(false);
  const [showTags, setShowTags] = useState(false);
  const [showVersions, setShowVersions] = useState(false);

  const dirty = content !== original;
  const currentPath = useRef(selected?.relPath);
  currentPath.current = selected?.relPath;
  const saved = useSavedDraft({
    kind: docType, scope: selected?.id ?? "", title: selected?.title ?? "",
    enabled: !!selected && selected.relPath === loadedPath,
    value: { content, base: original }, empty: !dirty,
    restore: data => {
      if (data.content === original) return false;
      if (data.base !== original) {
        setConflict({ local: data.content, disk: original });
        return false;
      }
      setContent(data.content);
    },
  });

  // 持久化当前页签的视图状态（选中项、模式、检索词、标签筛选），切换页面回来零重建
  useEffect(() => {
    patchDocTabView(docType, {
      selectedRelPath: selected?.relPath ?? null,
      mode,
      query,
      tagFilter,
    });
  }, [docType, selected?.relPath, mode, query, tagFilter]);

  const refreshList = useCallback(async () => {
    const data = await api.listDocuments(docType);
    setDocTabList(docType, data);
    setDocs(data);
    return data;
  }, [docType]);

  useEffect(() => {
    const cache = getDocTabCache(docType);
    if (cache.loaded && !cache.stale) {
      setLoading(false);
      return;
    }
    let active = true;
    refreshList()
      .then((data) => {
        if (!active) return;
        setSelected((prev) => {
          if (prev) {
            const matched = data.find((d) => d.relPath === prev.relPath);
            if (matched) return matched;
          }
          const savedPath = getDocTabCache(docType).selectedRelPath;
          if (savedPath) {
            const matched = data.find((d) => d.relPath === savedPath);
            if (matched) return matched;
          }
          return data[0] ?? null;
        });
      })
      .catch((error) => notify(errText(error), "error"))
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [docType, refreshList, notify]);

  useTauriEvent<{ docType?: string }>(
    "documents-changed",
    (payload) => {
      if (payload?.docType && payload.docType !== docType) {
        return;
      }
      void refreshList().catch(() => undefined);
    },
    { debounceMs: 150 },
  );

  useTauriEvent<ImportProgress>("import-progress", (payload) => {
    if (!activeImportJobRef.current || payload.jobId !== activeImportJobRef.current) {
      return;
    }
    setImportProgress(payload);
  });

  const selectedRelPath = selected?.relPath;
  const selectedUpdatedAt = selected?.updatedAt;
  useEffect(() => {
    setConflict(null);
    setLoadedPath("");
    setReadFailure("");
    setLinks([]);
    if (!selectedRelPath) {
      setContent("");
      setOriginal("");
      return;
    }
    // 先校验磁盘原文再恢复草稿，避免缓存掩盖外部修改。
    let active = true;
    api
      .readDocumentContent(selectedRelPath)
      .then((text) => {
        setCachedDocContent(selectedRelPath, text, selectedUpdatedAt ?? "");
        if (!active) return;
        setContent(text);
        setOriginal(text);
        setLoadedPath(selectedRelPath);
      })
      .catch((error) => { if (active) setReadFailure(errText(error)); });
    return () => {
      active = false;
    };
  }, [selectedRelPath, selectedUpdatedAt, retry]);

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
    if (!tagFilter) return source;
    return source.filter((doc) => parseTags(doc.tags).includes(tagFilter));
  }, [docs, hits, tagFilter]);

  const openDoc = async (doc: DocumentItem) => {
    if (doc.relPath === selected?.relPath) return;
    if (
      dirty &&
      !(await confirm({
        title: "切换文档",
        message: "文档有未提交的修改，已成功保存在本机的草稿可在下次打开时恢复。确定切换吗？",
      }))
    ) {
      return;
    }
    setSelected(doc);
  };

  const save = async () => {
    if (!selected || !dirty || saving || loadedPath !== selected.relPath) return false;
    const finish = saved.submission();
    setSaving(true);
    try {
      const disk = await api.readDocumentContent(selected.relPath);
      if (currentPath.current !== selected.relPath) return false;
      if (disk !== original) {
        setConflict({ disk, local: content });
        return false;
      }
      const updated = await api.saveDocument(selected.relPath, content);
      upsertDocInCache(docType, updated, content);
      if (!finish() || currentPath.current !== selected.relPath) return false;
      setOriginal(content);
      setSelected(updated);
      setDocs((prev) =>
        prev.map((doc) => (doc.relPath === updated.relPath ? updated : doc)),
      );
      notify("文档已保存", "success");
      return true;
    } catch (error) {
      notify(errText(error), "error");
      return false;
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!selected) return;
    const ok = await confirm({
      title: "删除文档",
      message: `确定删除「${selected.title}」吗？文件会从磁盘移除。`,
      danger: true,
    });
    if (!ok) return;
    try {
      const deletedPath = selected.relPath;
      await api.deleteDocument(deletedPath);
      removeDocFromCache(docType, deletedPath);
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
      upsertDocInCache(docType, doc);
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
    const jobId = `import-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
    activeImportJobRef.current = jobId;
    setCancellingImport(false);
    setImporting(kind);
    setImportProgress({
      jobId,
      stage: "scanning",
      scannedEntries: 0,
      total: 0,
      processed: 0,
      imported: 0,
      skipped: 0,
      currentFile: paths[0].split(/[\\/]/).pop() ?? paths[0],
      cancelled: false,
    });
    try {
      const result = await api.importDocuments(docType, paths, [], jobId);
      const data = await refreshList();
      if (result.imported.length > 0) {
        const first = data.find((doc) => doc.relPath === result.imported[0].relPath);
        if (first) setSelected(first);
      }
      const skipped = result.skipped
        .slice(0, 3)
        .map((item) => `${item.path.split(/[\\/]/).pop() ?? item.path}：${item.reason}`);
      if (result.cancelled) {
        notify(
          result.imported.length > 0
            ? `已取消导入：保留已处理的 ${result.imported.length} 篇文档`
            : "已取消导入",
          "info",
        );
        return;
      }
      const archiveNote =
        result.extractedArchives && result.extractedArchives > 0
          ? `已自动解压 ${result.extractedArchives} 个压缩包，`
          : "";
      const dedupCount = result.deduplicated ?? 0;
      if (result.imported.length === 0) {
        if (dedupCount > 0 && dedupCount === result.skipped.length) {
          notify(`${archiveNote}检测到 ${dedupCount} 个文件均已存在，已自动去重跳过`, "info");
          return;
        }
        notify(`没有导入任何文档${skipped.length ? `：${skipped.join("；")}` : ""}`, "error");
        return;
      }
      const otherSkipped = Math.max(0, result.skipped.length - dedupCount);
      const notes: string[] = [];
      if (dedupCount > 0) notes.push(`去重跳过 ${dedupCount} 个重复文件`);
      if (otherSkipped > 0) {
        notes.push(`跳过 ${otherSkipped} 个${skipped[0] ? `（${skipped[0]}）` : ""}`);
      }
      const suffix = notes.length > 0 ? `，${notes.join("，")}` : "";
      notify(`${archiveNote}已导入 ${result.imported.length} 篇文档${suffix}`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      activeImportJobRef.current = null;
      setImporting("");
      setImportProgress(null);
      setCancellingImport(false);
    }
  };

  const handleCancelImport = async () => {
    const jobId = activeImportJobRef.current;
    if (!jobId || cancellingImport) return;
    setCancellingImport(true);
    try {
      await api.cancelImport(jobId);
    } catch {
      setCancellingImport(false);
    }
  };

  const importFiles = async () => {
    try {
      const picked = await openDialog({
        multiple: true,
        title:
          docType === "knowledge"
            ? "选择要导入知识库的多模态文件或文档"
            : "选择要导入会议中心的多模态文件或文档",
        filters: [
          {
            name: "全部支持格式（文档/图片/视频/音频/压缩包）",
            extensions: [
              "md",
              "markdown",
              "txt",
              "csv",
              "tsv",
              "docx",
              "xlsx",
              "pptx",
              "pdf",
              "zip",
              "json",
              "jsonl",
              "yaml",
              "yml",
              "toml",
              "xml",
              "html",
              "htm",
              "log",
              "sql",
              "png",
              "jpg",
              "jpeg",
              "gif",
              "webp",
              "bmp",
              "svg",
              "avif",
              "mp4",
              "mov",
              "webm",
              "mkv",
              "avi",
              "m4v",
              "mp3",
              "wav",
              "m4a",
              "aac",
              "flac",
              "ogg",
            ],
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
    if (
      dirty &&
      !(await confirm({
        title: "放弃未保存修改",
        message: "当前文档有未保存的修改，重命名后这些修改会丢失，确定继续吗？",
      }))
    ) {
      setShowRename(false);
      return;
    }
    const oldRel = selected.relPath;
    const updated = await api.renameDocument(oldRel, clean);
    removeDocFromCache(docType, oldRel);
    const list = await refreshList();
    setSelected(list.find((doc) => doc.relPath === updated.relPath) ?? updated);
    setShowRename(false);
    notify("文档已重命名", "success");
  };

  const handleSaveTags = async (tags: string[]) => {
    if (!selected) return;
    if (dirty) {
      if (!(await save())) return;
    }
    const updated = await api.updateDocumentTags(selected.relPath, tags);
    upsertDocInCache(docType, updated);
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
      !(await confirm({
        title: "恢复历史版本",
        message: "当前文档有未保存的修改，恢复历史版本会覆盖编辑区内容，确定继续吗？",
      }))
    ) {
      return;
    }
    const updated = await api.restoreDocumentVersion(selected.relPath, version.id);
    const text = await api.readDocumentContent(updated.relPath);
    upsertDocInCache(docType, updated, text);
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
      const el = textareaRef.current;
      const start = el?.selectionStart;
      const end = el?.selectionEnd;
      if (dirty && !(await save())) return;
      const [all, linked] = await Promise.all([
        api.extractTodos(selected.relPath),
        projectsApi.meetingTasks(selected.id),
      ]);
      if (currentPath.current !== selected.relPath) return;
      const items = selectTodos(content, all, start, end);
      setLinks(linked);
      if (items.length === 0) {
        notify("没有识别到 `- [ ]` 形式的待办项", "info");
        return;
      }
      setTodos(items);
      setTodoChecked(items.flatMap((item, index) => linkFor(item, linked) ? [] : [index]));
      setShowTodos(true);
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setExtracting(false);
    }
  };

  const handleDistillMeeting = async () => {
    if (!selected) return;
    setDistilling(true);
    try {
      if (dirty) {
        if (!(await save())) return;
      }
      const res = await api.distillMeetingDocument(selected.relPath);
      setDistillResult(res);
      setShowDistill(true);
    } catch (error) {
      notify(`智能提炼失败：${errText(error)}`, "error");
    } finally {
      setDistilling(false);
    }
  };

  const handleOcrDoc = async () => {
    if (!selected) return;
    setOcring(true);
    try {
      if (dirty) {
        if (!(await save())) return;
      }
      const updated = await api.ocrWorkspaceDoc(selected.relPath);
      const text = await api.readDocumentContent(updated.relPath);
      upsertDocInCache(docType, updated, text);
      setContent(text);
      setOriginal(text);
      setSelected(updated);
      setDocs((prev) =>
        prev.map((doc) => (doc.relPath === updated.relPath ? updated : doc)),
      );
      notify("OCR 识别完成，正文已写入并同步全文检索", "success");
    } catch (error) {
      notify(`OCR 识别失败：${errText(error)}`, "error");
    } finally {
      setOcring(false);
    }
  };

  const handleScanDuplicates = async () => {
    setScanningDedup(true);
    try {
      const scan = await api.scanDuplicateDocuments(docType);
      if (scan.groups.length === 0) {
        notify(`已扫描 ${scan.totalScanned} 篇文档，未发现重复文件`, "success");
        return;
      }
      setDedupScan(scan);
      setShowDedup(true);
    } catch (error) {
      notify(`扫描重复文件失败：${errText(error)}`, "error");
    } finally {
      setScanningDedup(false);
    }
  };

  const handleConfirmDedup = async (relPaths: string[]) => {
    if (relPaths.length === 0) return;
    setCleaningDedup(true);
    try {
      const res = await api.deduplicateDocuments(docType, relPaths);
      for (const rel of res.removedPaths) {
        removeDocFromCache(docType, rel);
      }
      const data = await refreshList();
      if (selected && res.removedPaths.includes(selected.relPath)) {
        setSelected(data[0] ?? null);
      }
      setShowDedup(false);
      setDedupScan(null);
      const failNote = res.failed.length > 0 ? `，${res.failed.length} 篇清理失败` : "";
      notify(`已清理 ${res.removedCount} 篇重复文档（已安全移入 Trash）${failNote}`, "success");
    } catch (error) {
      notify(`清理重复文档失败：${errText(error)}`, "error");
    } finally {
      setCleaningDedup(false);
    }
  };

  const handleExtractArchive = async () => {
    if (!selected) return;
    setExtractingArchive(true);
    try {
      const result = await api.extractArchiveDocument(selected.relPath, false);
      const data = await refreshList();
      if (result.imported.length > 0) {
        const first = data.find((doc) => doc.relPath === result.imported[0].relPath);
        if (first) setSelected(first);
      }
      const dedupCount = result.deduplicated ?? 0;
      if (result.imported.length === 0 && dedupCount > 0) {
        notify(`压缩包内 ${dedupCount} 个文件均已存在，已自动去重跳过`, "info");
      } else if (result.imported.length === 0) {
        const reason = result.skipped[0]?.reason ?? "压缩包内没有可导入的受支持文件";
        notify(`解压未导入新文档：${reason}`, "error");
      } else {
        const dedupNote = dedupCount > 0 ? `，去重跳过 ${dedupCount} 个重复文件` : "";
        notify(`已解压导入 ${result.imported.length} 篇独立文档${dedupNote}`, "success");
      }
    } catch (error) {
      notify(`解压压缩包失败：${errText(error)}`, "error");
    } finally {
      setExtractingArchive(false);
    }
  };

  const handleInsertDistillSummary = (markdownBlock: string) => {
    const trimmed = content.trimStart();
    if (trimmed.startsWith("---\n")) {
      const endIdx = trimmed.indexOf("\n---", 4);
      if (endIdx !== -1) {
        const fmEnd = endIdx + 4;
        const head = trimmed.slice(0, fmEnd);
        const rest = trimmed.slice(fmEnd).replace(/^\n+/, "");
        setContent(`${head}\n\n${markdownBlock}\n${rest}`);
        return;
      }
    }
    setContent(`${markdownBlock}\n${content}`);
  };

  const markCompleted = async () => {
    if (!selected || dirty || todoSubmitting) return;
    setTodoSubmitting(true);
    try {
      const linked = await projectsApi.meetingTasks(selected.id);
      const disk = await api.readDocumentContent(selected.relPath);
      if (currentPath.current !== selected.relPath) return;
      if (disk !== original) {
        notify("会议原文已变化，请重新打开并核对待办。", "error");
        return;
      }
      const result = checkCompleted(disk, linked);
      if (result.skipped.length > 0) {
        notify("已完成任务对应的原文行存在变更，请核对后手动勾选。", "error");
        return;
      }
      if (!result.changed) {
        notify("没有可以回写的已完成任务。", "info");
        return;
      }
      setContent(result.content);
      setShowTodos(false);
      notify(`已在编辑区勾选 ${result.changed} 项，请检查后保存。`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setTodoSubmitting(false);
    }
  };

  const createTasksFromTodos = async () => {
    if (!selected) return;
    if (todoSubmitting) return;
    const chosen = todos.filter((item, index) => todoChecked.includes(index) && !linkFor(item, links));
    if (chosen.length === 0) {
      notify("请至少勾选一条待办", "error");
      return;
    }
    setTodoSubmitting(true);
    try {
      const [disk, docs] = await Promise.all([
        api.readDocumentContent(selected.relPath),
        projectsApi.documents(),
      ]);
      if (currentPath.current !== selected.relPath || disk !== original) {
        notify("会议原文已变化，请重新提取待办。", "error");
        return;
      }
      const projectId = docs.find(d => d.id === selected.id)?.projectId;
      const created = await api.createTasksFromTodos(
        chosen.map((item) => ({
          title: item.text,
          todoLine: item.line,
          projectId: projectId ?? null,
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
        <div className="flex flex-wrap items-center justify-end gap-2">
          {docType==="knowledge" && <KnowledgeHealth/>}
          <SecondaryButton
            onClick={() => void importFiles()}
            disabled={importing !== ""}
            title="批量导入图片、视频、音频、ZIP 压缩包（自动解压）、PDF、Word、Excel、PPT、HTML、Markdown、TXT 等文件，自动去重"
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
            title="选择本地目录，递归导入其中的文档与压缩包（自动解压并去重）"
          >
            {importing === "dir" ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <FolderInput size={14} />
            )}{" "}
            导入目录
          </SecondaryButton>
          <SecondaryButton
            onClick={() => void handleScanDuplicates()}
            disabled={scanningDedup || importing !== ""}
            title="扫描当前目录的重复文档（按原文件哈希与正文内容比对），一键安全清理"
          >
            {scanningDedup ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <CopyCheck size={14} />
            )}{" "}
            去重
          </SecondaryButton>
          <SecondaryButton onClick={() => void rescan()} title="重新扫描磁盘文档">
            <RefreshCw size={14} /> 同步
          </SecondaryButton>
          <SecondaryButton
            onClick={() => setShowQaDrawer((v) => !v)}
            title="针对当前筛选文档或标签进行跨文档提问并附带原文引用"
            className={showQaDrawer ? "border-indigo-300 bg-indigo-50 text-indigo-700" : undefined}
          >
            <MessageSquareQuote size={14} /> 跨文档问答
          </SecondaryButton>
          <PrimaryButton onClick={() => setShowNew(true)}>
            <Plus size={15} /> {newLabel}
          </PrimaryButton>
        </div>
      </header>

      {importing !== "" && importProgress ? (
        <div className="border-b border-indigo-100 bg-indigo-50/80 px-8 py-2.5 text-xs text-slate-700">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <Loader2 size={14} className="shrink-0 animate-spin text-indigo-600" />
              <span className="font-medium text-indigo-900">
                {importProgress.stage === "scanning"
                  ? `正在扫描目录（已扫描 ${importProgress.scannedEntries} 项，匹配 ${importProgress.total} 个受支持文件）`
                  : importProgress.stage === "extracting"
                    ? `正在自动解压压缩包（已展开 ${importProgress.total} 个受支持文件）`
                    : importProgress.stage === "indexing"
                      ? docType === "meeting"
                        ? "正在写入会议纪要全文索引…"
                        : "正在写入知识库全文索引…"
                      : `正在导入（${importProgress.processed}/${Math.max(importProgress.total, 1)}）`}
              </span>
              {importProgress.currentFile ? (
                <span className="truncate text-[11px] text-slate-500">
                  · {importProgress.currentFile}
                </span>
              ) : null}
            </div>
            <div className="flex shrink-0 items-center gap-3 text-[11px] text-slate-600">
              <span>
                成功 <strong className="text-emerald-700">{importProgress.imported}</strong> · 跳过{" "}
                <strong className="text-slate-700">{importProgress.skipped}</strong>
                {importProgress.stage === "importing" && importProgress.total > 0
                  ? ` · ${Math.round((importProgress.processed / importProgress.total) * 100)}%`
                  : ""}
              </span>
              <button
                type="button"
                onClick={() => void handleCancelImport()}
                disabled={cancellingImport || importProgress.stage === "indexing"}
                className="rounded-md border border-indigo-200 bg-white px-2.5 py-1 text-[11px] font-medium text-slate-700 transition hover:bg-slate-50 disabled:cursor-not-allowed disabled:opacity-50"
              >
                {cancellingImport ? "正在取消…" : "取消导入"}
              </button>
            </div>
          </div>
          <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-indigo-100">
            {importProgress.stage === "importing" && importProgress.total > 0 ? (
              <div
                className="h-full rounded-full bg-indigo-600 transition-all duration-200"
                style={{
                  width: `${Math.min(
                    100,
                    Math.max(4, Math.round((importProgress.processed / importProgress.total) * 100)),
                  )}%`,
                }}
              />
            ) : (
              <div className="h-full w-1/3 animate-pulse rounded-full bg-indigo-500" />
            )}
          </div>
        </div>
      ) : null}

      <div className="flex min-h-0 flex-1">
        <DocSidebar
          docType={docType}
          docsCount={docs.length}
          filtered={filtered}
          selectedRelPath={selected?.relPath}
          query={query}
          onQueryChange={setQuery}
          allTags={allTags}
          tagFilter={tagFilter}
          onTagFilterChange={setTagFilter}
          loading={loading}
          searching={searching}
          hasHits={hits !== null}
          initialScrollTop={initialCache.scrollTop}
          onScrollTopChange={(top) => patchDocTabView(docType, { scrollTop: top })}
          onSelect={(doc) => void openDoc(doc)}
        />

        {selected && loadedPath === selected.relPath ? (
          <DocEditorPane
            draftStatus={saved.status}
            doc={selected}
            docType={docType}
            content={content}
            onContentChange={setContent}
            dirty={dirty}
            saving={saving}
            mode={mode}
            onModeChange={setMode}
            textareaRef={textareaRef}
            enableTodoExtract={enableTodoExtract}
            extracting={extracting}
            onExtractTodos={() => void extractTodos()}
            distilling={distilling}
            onDistillMeeting={enableTodoExtract ? () => void handleDistillMeeting() : undefined}
            ocring={ocring}
            onOcrDoc={() => void handleOcrDoc()}
            extractingArchive={extractingArchive}
            onExtractArchive={() => void handleExtractArchive()}
            onSave={() => void save()}
            notify={notify}
            onRename={() => setShowRename(true)}
            onEditTags={() => setShowTags(true)}
            onShowVersions={() => setShowVersions(true)}
            onOpenExternal={() =>
              api
                .openDocument(selected.relPath)
                .catch((error) => notify(errText(error), "error"))
            }
            onDelete={() => void handleDelete()}
          />
        ) : selected ? (
          <div className="flex flex-1 items-center justify-center gap-3 text-sm text-slate-500">
            {readFailure ? <><span role="alert">{readFailure}</span>
              <SecondaryButton onClick={() => setRetry(r => r + 1)}>重新读取</SecondaryButton></> : "正在读取文档…"}
          </div>
        ) : (
          <div className="flex flex-1 items-center justify-center p-8">
            <EmptyState
              icon={
                docType === "knowledge" ? <FileText size={22} /> : <CalendarDays size={22} />
              }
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

        <KnowledgeQaDrawer
          open={showQaDrawer}
          onClose={() => setShowQaDrawer(false)}
          docType={docType}
          activeTag={tagFilter || null}
          filteredDocs={filtered}
          currentDoc={selected}
          notify={notify}
          onSelectCitation={(cit) => {
            knowledge<string>("history",{doc:cit.docId,version:cit.version}).then(body=>setCitation({title:cit.title+" · 版本 "+cit.version+" · "+cit.location,body,line:cit.line})).catch(e=>notify(errText(e),"error"));
          }}
        />
      </div>

      {citation&&<Modal open title={citation.title} onClose={()=>setCitation(undefined)}>
        <p className="mb-3 text-xs text-slate-500">引用时的正文片段 · 此版本仅供追溯</p>
        {citation.body.split("\n").slice(Math.max(0,citation.line-5),citation.line+4).map((s,i)=>{
          const line=Math.max(0,citation.line-5)+i+1;
          return <p key={line} className={"whitespace-pre-wrap break-all px-2 py-1 text-sm "+(line===citation.line?"bg-amber-100 text-amber-950":"text-slate-600")}>{line}  {s}</p>
        })}
      </Modal>}
      <CreateDocModal
        open={showNew}
        label={newLabel}
        creating={creating}
        title={newTitle}
        tags={newTags}
        onTitleChange={setNewTitle}
        onTagsChange={setNewTags}
        onClose={() => setShowNew(false)}
        onSubmit={() => void handleCreate()}
      />

      <Modal open={!!conflict} title="磁盘原文与草稿不一致" onClose={() => setConflict(null)}
        description="保存前请核对。使用草稿只会更新编辑区，仍需手动保存。"
        footer={<>
          <SecondaryButton onClick={() => {
            if (conflict) { setContent(conflict.disk); setOriginal(conflict.disk); }
            setConflict(null);
          }}>查看磁盘原文</SecondaryButton>
          <PrimaryButton onClick={() => {
            if (conflict) { setContent(conflict.local); setOriginal(conflict.disk); }
            setConflict(null);
          }}>使用草稿继续编辑</PrimaryButton>
        </>}>
        <div className="grid grid-cols-2 gap-3 text-sm">
          <div>磁盘原文<pre className="mt-2 whitespace-pre-wrap break-all text-xs">{conflict?.disk}</pre></div>
          <div>本机草稿<pre className="mt-2 whitespace-pre-wrap break-all text-xs">{conflict?.local}</pre></div>
        </div>
      </Modal>
      <ExtractTodosModal
        links={links}
        onMarkCompleted={() => void markCompleted()}
        open={showTodos}
        bootstrap={bootstrap}
        todos={todos}
        checked={todoChecked}
        tool={todoTool}
        autoRun={todoAutoRun}
        submitting={todoSubmitting}
        onToggle={(index) =>
          setTodoChecked((prev) =>
            prev.includes(index) ? prev.filter((i) => i !== index) : [...prev, index],
          )
        }
        onToolChange={setTodoTool}
        onAutoRunChange={setTodoAutoRun}
        onClose={() => setShowTodos(false)}
        onSubmit={() => void createTasksFromTodos()}
      />

      {selected ? (
        <DistillMeetingModal
          open={showDistill}
          docTitle={selected.title}
          docId={selected.id}
          bootstrap={bootstrap}
          result={distillResult}
          onClose={() => setShowDistill(false)}
          onInsertSummary={handleInsertDistillSummary}
          notify={notify}
        />
      ) : null}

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

      <DeduplicateModal
        open={showDedup}
        scan={dedupScan}
        cleaning={cleaningDedup}
        onClose={() => setShowDedup(false)}
        onConfirm={(paths) => void handleConfirmDedup(paths)}
      />
    </div>
  );
}
