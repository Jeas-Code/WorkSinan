import { useEffect, useMemo, useRef, useState } from "react";
import type {
  ClipboardEvent as ReactClipboardEvent,
  DragEvent as ReactDragEvent,
} from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  CalendarDays,
  FileText,
  FolderOpen,
  FolderSearch,
  History,
  Loader2,
  Paperclip,
  Play,
  X,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  Attachment,
  AttachmentInput,
  Bootstrap,
  DocumentItem,
  NewTaskInput,
  TagInfo,
  TaskItem,
  ToastTone,
} from "../../lib/types";
import { cn, errText, parseTags } from "../../lib/utils";
import {
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  textareaClass,
  Toggle,
} from "../../components/ui";
import {
  ATTACHMENT_MAX_BYTES,
  baseName,
  readFileAsDataUrl,
  readWorkDirHistory,
  rememberWorkDir,
  TAG_NAME_MAX,
  tagColorClass,
  TASK_TAG_MAX,
  workDirLabel,
  writeWorkDirHistory,
} from "./helpers";
import type { PendingAttachment } from "./helpers";
import { AttachmentPill, IconAction } from "./TaskWidgets";

export interface TaskFormModalProps {
  open: boolean;
  task: TaskItem | null;
  onClose: () => void;
  bootstrap: Bootstrap;
  documents: DocumentItem[];
  tags: TagInfo[];
  onTagsChanged: () => void;
  onDocumentsChanged: () => void;
  notify: (message: string, tone?: ToastTone) => void;
  onSaved: () => void;
}

export function TaskFormModal({
  open,
  task,
  onClose,
  bootstrap,
  documents,
  tags,
  onTagsChanged,
  onDocumentsChanged,
  notify,
  onSaved,
}: TaskFormModalProps) {
  const defaultTool = bootstrap.tools.find((tool) => tool.mode === "cli")?.key ?? "";
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [workDir, setWorkDir] = useState("");
  const [workDirHistory, setWorkDirHistory] = useState<string[]>([]);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [selectedDocs, setSelectedDocs] = useState<string[]>([]);
  const [selectedTags, setSelectedTags] = useState<string[]>([]);
  const [newTag, setNewTag] = useState("");
  const [creatingTag, setCreatingTag] = useState(false);
  const [tool, setTool] = useState(defaultTool);
  const [autoRun, setAutoRun] = useState(false);
  const [docQuery, setDocQuery] = useState("");
  const [submitting, setSubmitting] = useState<"create" | "dispatch" | "">("");
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [pendingAttachments, setPendingAttachments] = useState<PendingAttachment[]>([]);
  const [dragActive, setDragActive] = useState(false);
  const [importingDocs, setImportingDocs] = useState(false);
  /** 新建流程中已落库的任务 ID：附件上传失败后重试时复用，避免重复建任务 */
  const createdTaskId = useRef<string | null>(null);

  useEffect(() => {
    if (!open) return;
    if (task) {
      setTitle(task.title);
      setDescription(task.description);
      setWorkDir(task.workDir ?? "");
      setSelectedDocs(task.contextDocIds);
      setSelectedTags(task.tags ?? []);
      setTool(task.assignedTool ?? "");
      setAutoRun(task.autoRun);
      setAttachments(task.attachments ?? []);
    } else {
      setTitle("");
      setDescription("");
      setWorkDir("");
      setSelectedDocs([]);
      setSelectedTags([]);
      setTool(defaultTool);
      setAutoRun(false);
      setAttachments([]);
    }
    setDocQuery("");
    setNewTag("");
    setSubmitting("");
    setPendingAttachments([]);
    setDragActive(false);
    setWorkDirHistory(readWorkDirHistory());
    setHistoryOpen(false);
    createdTaskId.current = null;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, task?.id, defaultTool]);

  // 历史下拉点外部自动收起，避免挡住下面的标签与文档区
  useEffect(() => {
    if (!historyOpen) return;
    const handle = (event: MouseEvent) => {
      const target = event.target as HTMLElement | null;
      if (!target?.closest("[data-workdir-history]")) setHistoryOpen(false);
    };
    document.addEventListener("mousedown", handle);
    return () => document.removeEventListener("mousedown", handle);
  }, [historyOpen]);

  const pickHistoryDir = (path: string) => {
    setWorkDir(path);
    setWorkDirHistory(rememberWorkDir(path));
    setHistoryOpen(false);
  };

  const forgetHistoryDir = (path: string) => {
    const next = readWorkDirHistory().filter((item) => item !== path);
    writeWorkDirHistory(next);
    setWorkDirHistory(next);
  };

  const toggleTag = (name: string) => {
    setSelectedTags((prev) => {
      if (prev.includes(name)) return prev.filter((item) => item !== name);
      if (prev.length >= TASK_TAG_MAX) return prev;
      return [...prev, name];
    });
  };

  const addTag = async () => {
    const name = newTag.trim().replace(/^#/, "").trim();
    if (!name) return;
    if (selectedTags.includes(name)) {
      setNewTag("");
      return;
    }
    if (selectedTags.length >= TASK_TAG_MAX) {
      notify(`单个任务最多挂 ${TASK_TAG_MAX} 个标签`, "error");
      return;
    }
    setCreatingTag(true);
    try {
      const created = await api.createTag(name);
      setSelectedTags((prev) =>
        prev.includes(created.name) ? prev : [...prev, created.name],
      );
      setNewTag("");
      onTagsChanged();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setCreatingTag(false);
    }
  };

  const removeTagEverywhere = async (name: string, taskCount: number) => {
    const message =
      taskCount > 0
        ? `删除标签「${name}」？它当前挂在 ${taskCount} 个任务上，删除后会一并从这些任务移除。`
        : `删除标签「${name}」？`;
    if (!window.confirm(message)) return;
    try {
      await api.deleteTag(name);
      setSelectedTags((prev) => prev.filter((item) => item !== name));
      onTagsChanged();
      notify("标签已删除", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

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
    setSelectedDocs((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  };

  const pickWorkDir = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择 AI 工作目录",
      });
      if (typeof picked === "string") {
        setWorkDir(picked);
        // 选过就记住，下次新建任务可以直接从历史下拉里选
        setWorkDirHistory(rememberWorkDir(picked));
      }
    } catch (error) {
      notify(`选择目录失败：${errText(error)}`, "error");
    }
  };

  /** 粘贴 / 拖拽进来的 File 先读成 data URL，落库时再交给后端解码 */
  const addBrowserFiles = async (files: File[]) => {
    if (files.length === 0) return;
    const accepted = files.filter((file) => {
      if (file.size > ATTACHMENT_MAX_BYTES) {
        notify(`「${file.name}」超过 50MB，未添加`, "error");
        return false;
      }
      return true;
    });
    if (accepted.length === 0) return;
    try {
      const items = await Promise.all(
        accepted.map(async (file, index) => {
          const dataUrl = await readFileAsDataUrl(file);
          const isImage = file.type.startsWith("image/");
          return {
            key: `${Date.now()}-${index}-${file.name}`,
            name: file.name || `粘贴的图片-${index + 1}.png`,
            size: file.size,
            dataBase64: dataUrl,
            preview: isImage ? dataUrl : undefined,
          } satisfies PendingAttachment;
        }),
      );
      setPendingAttachments((prev) => [...prev, ...items]);
      notify(`已添加 ${items.length} 个附件，保存任务后生效`, "success");
    } catch (error) {
      notify(`读取附件失败：${errText(error)}`, "error");
    }
  };

  /** 直接在描述框里 Ctrl+V：截图、复制的图片、复制的文件都会落到附件里 */
  const handleDescriptionPaste = (event: ReactClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(event.clipboardData?.files ?? []);
    if (files.length === 0) return;
    event.preventDefault();
    void addBrowserFiles(files);
  };

  const handleDescriptionDrop = (event: ReactDragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragActive(false);
    // Tauri 关闭了原生拖放拦截，这里拿到的是浏览器 File，可直接读内容
    const files = Array.from(event.dataTransfer?.files ?? []);
    if (files.length > 0) void addBrowserFiles(files);
  };

  const pickAttachments = async () => {
    try {
      const picked = await openDialog({
        multiple: true,
        title: "选择要附加的图片或文件",
        filters: [
          {
            name: "图片与文档",
            extensions: [
              "png",
              "jpg",
              "jpeg",
              "gif",
              "webp",
              "bmp",
              "svg",
              "pdf",
              "doc",
              "docx",
              "xls",
              "xlsx",
              "ppt",
              "pptx",
              "txt",
              "md",
              "csv",
              "json",
              "zip",
            ],
          },
        ],
      });
      if (!picked) return;
      const list = Array.isArray(picked) ? picked : [picked];
      setPendingAttachments((prev) => {
        const added: PendingAttachment[] = [];
        for (const path of list) {
          if (prev.some((item) => item.path === path)) continue;
          added.push({ key: `path-${path}`, name: baseName(path), size: 0, path });
        }
        return [...prev, ...added];
      });
    } catch (error) {
      notify(`选择附件失败：${errText(error)}`, "error");
    }
  };

  const removeSavedAttachment = async (attachment: Attachment) => {
    if (!task) return;
    if (!window.confirm(`删除附件「${attachment.name}」？`)) return;
    try {
      const updated = await api.deleteTaskAttachment(task.id, attachment.id);
      setAttachments(updated.attachments ?? []);
      notify("附件已删除", "success");
      onSaved();
    } catch (error) {
      notify(errText(error), "error");
    }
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
      setSelectedDocs((prev) => [...new Set([...prev, ...ids])]);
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

  /** 待上传附件统一在任务落库后提交：新建任务需要先拿到任务 ID */
  const uploadPending = async (taskId: string) => {
    if (pendingAttachments.length === 0) return;
    const files: AttachmentInput[] = pendingAttachments.map((item) =>
      item.path
        ? { name: item.name, path: item.path }
        : { name: item.name, dataBase64: item.dataBase64 },
    );
    await api.saveTaskAttachments(taskId, files);
    setPendingAttachments([]);
  };

  const submit = async (dispatchNow: boolean) => {
    if (!title.trim()) {
      notify("请填写任务标题", "error");
      return;
    }
    if (dispatchNow && !tool) {
      notify("请选择要派发的 AI 工具", "error");
      return;
    }
    // 手输的目录也纳入历史，方便下次快速选择
    if (workDir.trim()) setWorkDirHistory(rememberWorkDir(workDir));
    setSubmitting(dispatchNow ? "dispatch" : "create");
    try {
      const input: NewTaskInput = {
        title: title.trim(),
        description: description.trim(),
        contextDocIds: selectedDocs,
        assignedTool: tool || null,
        autoRun,
        tags: selectedTags,
        workDir: workDir.trim() || null,
      };
      // 新建时先落任务再传附件；如果附件上传失败，用户重试时不能再建一条重复任务，
      // 所以把已创建的任务 ID 记住，后续保存走更新。
      const editingId = task?.id;
      let finalId: string | null = editingId ?? createdTaskId.current ?? null;
      if (finalId) {
        await api.updateTask(finalId, input);
        // 附件是独立命令维护的，这里只补交新增的待上传项
        await uploadPending(finalId);
      } else {
        const created = await api.createTask(input);
        createdTaskId.current = created.id;
        finalId = created.id;
        // 附件必须在派发前落库，否则上下文文件里不会有它们
        await uploadPending(created.id);
      }
      if (dispatchNow && !editingId && finalId) {
        await api.dispatchTask(finalId, tool);
      }
      notify(
        editingId
          ? "任务已更新"
          : dispatchNow
            ? "任务已创建并派发"
            : "任务已创建",
        "success",
      );
      onSaved();
      onClose();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSubmitting("");
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={task ? "编辑任务" : "新建待办"}
      description="任务描述与勾选的文档会写入上下文文件；选择本地工作目录后，AI 可按任务检索并修改该目录内容"
      width="max-w-3xl"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          {task ? (
            <PrimaryButton
              onClick={() => void submit(false)}
              disabled={submitting !== ""}
            >
              {submitting !== "" ? (
                <Loader2 size={13} className="animate-spin" />
              ) : null}
              保存修改
            </PrimaryButton>
          ) : (
            <>
              <SecondaryButton
                onClick={() => void submit(false)}
                disabled={submitting !== ""}
              >
                {submitting === "create" ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : null}
                仅创建
              </SecondaryButton>
              <PrimaryButton
                onClick={() => void submit(true)}
                disabled={submitting !== "" || !tool}
              >
                {submitting === "dispatch" ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Play size={13} />
                )}
                创建并派发
              </PrimaryButton>
            </>
          )}
        </>
      }
    >
      <div className="space-y-4">
        <Field label="任务标题">
          <input
            autoFocus
            value={title}
            onChange={(event) => setTitle(event.target.value)}
            placeholder="例如：整理首版需求清单并输出 PRD 草稿"
            className={inputClass}
          />
        </Field>
        <div>
          <div className="mb-1.5 flex items-center justify-between">
            <span className="text-xs font-medium text-slate-600">
              任务描述 <span className="font-normal text-slate-400">（可选）</span>
            </span>
            <span className="text-[11px] text-slate-400">
              支持拖拽 / 粘贴图片与附件
            </span>
          </div>
          <div
            className="relative"
            onDragOver={(event) => {
              event.preventDefault();
              setDragActive(true);
            }}
            onDragLeave={() => setDragActive(false)}
            onDrop={handleDescriptionDrop}
          >
            <textarea
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              onPaste={handleDescriptionPaste}
              placeholder="补充目标、约束、期望的产物形式…（可直接 Ctrl+V 粘贴截图）"
              className={cn(
                textareaClass,
                dragActive && "border-indigo-400 ring-2 ring-indigo-100",
              )}
              rows={3}
            />
            {dragActive ? (
              <div className="pointer-events-none absolute inset-0 flex items-center justify-center rounded-lg border-2 border-dashed border-indigo-300 bg-indigo-50/80 text-[11px] font-medium text-indigo-600">
                松手即可添加为附件
              </div>
            ) : null}
          </div>
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            {attachments.map((attachment) => (
              <AttachmentPill
                key={attachment.id}
                name={attachment.name}
                kind={attachment.kind}
                size={attachment.size}
                onRemove={() => void removeSavedAttachment(attachment)}
              />
            ))}
            {pendingAttachments.map((item) => (
              <AttachmentPill
                key={item.key}
                name={item.name}
                size={item.size}
                preview={item.preview}
                onRemove={() =>
                  setPendingAttachments((prev) => prev.filter((p) => p.key !== item.key))
                }
              />
            ))}
            <SecondaryButton onClick={() => void pickAttachments()} className="px-2 py-1">
              <Paperclip size={12} /> 添加附件
            </SecondaryButton>
            {pendingAttachments.length > 0 ? (
              <span className="text-[10.5px] text-amber-600">
                {pendingAttachments.length} 个附件待保存（点「保存修改」后生效）
              </span>
            ) : null}
          </div>
          <p className="mt-1 text-[11px] leading-4 text-slate-400">
            图片与附件会复制到工作区，派发时随上下文一起交给 AI；执行后可在任务卡片点「复制附件」，
            直接粘贴进 CLI 或 AI 客户端。
          </p>
        </div>

        <Field label="AI 工作目录" hint="可选，选中后 AI 可读写">
          <div className="flex items-center gap-2">
            <input
              value={workDir}
              onChange={(event) => setWorkDir(event.target.value)}
              placeholder="选择代码项目或资料目录，AI 会按任务检索并修改其中内容"
              className={inputClass}
            />
            <SecondaryButton onClick={() => void pickWorkDir()} className="shrink-0">
              <FolderSearch size={13} /> 选择目录
            </SecondaryButton>
            {workDirHistory.length > 0 ? (
              <div
                className="relative shrink-0"
                title="从最近使用的目录中快速选择"
                data-workdir-history
              >
                <SecondaryButton
                  onClick={() => setHistoryOpen((prev) => !prev)}
                  className="whitespace-nowrap"
                >
                  <History size={13} /> 历史
                </SecondaryButton>
                {historyOpen ? (
                  <div className="absolute right-0 top-full z-20 mt-1 w-80 overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xl">
                    <div className="flex items-center justify-between border-b border-slate-100 px-3 py-2 text-[11px] text-slate-400">
                      <span>最近使用的目录</span>
                      <span>点击填入</span>
                    </div>
                    <ul className="max-h-60 overflow-y-auto py-1">
                      {workDirHistory.map((path) => (
                        <li key={path} className="group flex items-center gap-1 px-1">
                          <button
                            type="button"
                            onClick={() => pickHistoryDir(path)}
                            title={path}
                            className="flex min-w-0 flex-1 items-start gap-2 rounded-lg px-2 py-2 text-left transition hover:bg-slate-50"
                          >
                            <FolderOpen size={13} className="mt-0.5 shrink-0 text-slate-400" />
                            <span className="min-w-0 flex-1">
                              <span className="block truncate text-xs font-medium text-slate-700">
                                {workDirLabel(path)}
                              </span>
                              <span className="block truncate text-[10.5px] text-slate-400">
                                {path}
                              </span>
                            </span>
                          </button>
                          <button
                            type="button"
                            onClick={() => forgetHistoryDir(path)}
                            title="从历史中移除"
                            className="shrink-0 rounded p-1 text-slate-300 opacity-0 transition hover:text-rose-500 group-hover:opacity-100"
                          >
                            <X size={12} />
                          </button>
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : null}
              </div>
            ) : null}
            {workDir ? (
              <IconAction title="清除工作目录" onClick={() => setWorkDir("")}>
                <X size={14} />
              </IconAction>
            ) : null}
          </div>
          <p className="mt-1 text-[11px] leading-4 text-amber-600/90">
            选中后 AI 会以该目录为工作目录，可按任务修改项目文件（仅改动相关内容）；交付产物仍写入任务产物目录。
          </p>
        </Field>

        <div>
          <div className="mb-1.5 flex items-center justify-between">
            <span className="text-xs font-medium text-slate-600">任务标签</span>
            <span className="text-[11px] text-slate-400">
              已选 {selectedTags.length} / {TASK_TAG_MAX}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {tags.map((tag) => {
              const active = selectedTags.includes(tag.name);
              const full = !active && selectedTags.length >= TASK_TAG_MAX;
              return (
                <span key={tag.name} className="group relative">
                  <button
                    type="button"
                    onClick={() => toggleTag(tag.name)}
                    disabled={full}
                    title={active ? "取消选择" : "选中该标签"}
                    className={cn(
                      "rounded-md px-2 py-1 text-[11px] ring-1 ring-inset transition",
                      active
                        ? cn(tagColorClass(tag.name), "font-medium")
                        : "bg-white text-slate-500 ring-slate-200 hover:bg-slate-50",
                      full && "cursor-not-allowed opacity-40",
                    )}
                  >
                    {tag.name}
                    <span className="ml-1 text-[9px] opacity-60">{tag.taskCount}</span>
                  </button>
                  <button
                    type="button"
                    title="从所有任务中删除该标签"
                    onClick={() => void removeTagEverywhere(tag.name, tag.taskCount)}
                    className="absolute -right-1 -top-1 hidden h-3.5 w-3.5 items-center justify-center rounded-full bg-white text-slate-400 ring-1 ring-slate-200 transition hover:text-rose-500 group-hover:flex"
                  >
                    <X size={9} />
                  </button>
                </span>
              );
            })}
            <span className="relative">
              <input
                value={newTag}
                onChange={(event) => setNewTag(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void addTag();
                  }
                }}
                maxLength={TAG_NAME_MAX}
                placeholder="+ 新标签"
                className="w-28 rounded-md border border-dashed border-slate-300 px-2 py-1 text-[11px] text-slate-700 outline-none transition focus:border-indigo-400"
              />
              {creatingTag ? (
                <Loader2
                  size={11}
                  className="absolute right-1.5 top-1/2 -translate-y-1/2 animate-spin text-indigo-500"
                />
              ) : null}
            </span>
            {tags.length === 0 ? (
              <span className="text-[10.5px] text-slate-400">
                输入名称后回车即可新建分类标签
              </span>
            ) : null}
          </div>
        </div>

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

        <div className="grid grid-cols-2 gap-4">
          <Field label="执行工具">
            <select
              value={tool}
              onChange={(event) => setTool(event.target.value)}
              className={inputClass}
            >
              <option value="">暂不分配</option>
              <optgroup label="CLI（后台自动执行）">
                {bootstrap.tools
                  .filter((item) => item.mode === "cli")
                  .map((item) => (
                    <option key={item.key} value={item.key}>
                      {item.name}
                    </option>
                  ))}
              </optgroup>
              <optgroup label="桌面客户端（一键唤起）">
                {bootstrap.tools
                  .filter((item) => item.mode === "desktop")
                  .map((item) => (
                    <option key={item.key} value={item.key}>
                      {item.name}
                    </option>
                  ))}
              </optgroup>
            </select>
          </Field>
          <div className="flex flex-col justify-end pb-2">
            <Toggle
              checked={autoRun}
              onChange={setAutoRun}
              label="允许主动巡检自动执行（仅 CLI 工具）"
            />
          </div>
        </div>
      </div>
    </Modal>
  );
}
