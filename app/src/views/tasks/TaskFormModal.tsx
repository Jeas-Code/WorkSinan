import { useEffect, useMemo, useRef, useState } from "react";
import type {
  ClipboardEvent as ReactClipboardEvent,
  DragEvent as ReactDragEvent,
} from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Check, Loader2, Paperclip, Play, Search, Sparkles, X } from "lucide-react";
import { api } from "../../lib/api";
import { projectsApi, type AutonomyMode, type Project } from "../../lib/projects";
import { useSavedDraft } from "../../lib/useSavedDraft";
import { employeeSummary, matchesEmployee, recommendEmployees } from "../../lib/employeeDirectory";
import type {
  Attachment,
  AttachmentInput,
  Bootstrap,
  DigitalEmployee,
  DocumentItem,
  NewTaskInput,
  TagInfo,
  TaskItem,
  ToastTone,
  ToolRecommendation,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import {
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  textareaClass,
  Toggle,
} from "../../components/ui";
import { useConfirm } from "../../lib/confirm";
import {
  ATTACHMENT_MAX_BYTES,
  baseName,
  readFileAsDataUrl,
  rememberWorkDir,
} from "./helpers";
import type { PendingAttachment } from "./helpers";
import { AttachmentPill } from "./TaskWidgets";
import { WorkDirField } from "./form/WorkDirField";
import { TagSelectorField } from "./form/TagSelectorField";
import { ContextDocsField } from "./form/ContextDocsField";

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
  const confirm = useConfirm();
  const defaultTool =
    bootstrap.tools.find((tool) => tool.mode === "cli" || tool.mode === "cloud")?.key ?? "";
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [workDir, setWorkDir] = useState("");
  const [selectedDocs, setSelectedDocs] = useState<string[]>([]);
  const [selectedTags, setSelectedTags] = useState<string[]>([]);
  const [tool, setTool] = useState(defaultTool);
  const [employeeId, setEmployeeId] = useState("");
  const [employeeQuery, setEmployeeQuery] = useState("");
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [autoRun, setAutoRun] = useState(false);
  const [priority, setPriority] = useState(0);
  const [verifyCmd, setVerifyCmd] = useState("");
  const [autoApprove, setAutoApprove] = useState(false);
  const [maxRetries, setMaxRetries] = useState(0);
  const [dependsOnIds, setDependsOnIds] = useState<string[]>([]);
  const [projectId, setProjectId] = useState("");
  const [projects, setProjects] = useState<Project[]>([]);
  const [allowedDocs, setAllowedDocs] = useState<Set<string> | null>(null);
  const [visibleDocs, setVisibleDocs] = useState<DocumentItem[]>([]);
  const [autonomyMode, setMode] = useState<AutonomyMode | null>(null);
  const [weak, setWeak] = useState<string[]>([]);
  const [scheduledAt, setScheduledAt] = useState("");
  const [depPage, setDepPage] = useState(0);
  const [depTotal, setDepTotal] = useState(0);
  const [depLoading, setDepLoading] = useState(false);
  const [depQuery, setDepQuery] = useState("");
  const [candidateTasks, setCandidateTasks] = useState<TaskItem[]>([]);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [submitting, setSubmitting] = useState<"create" | "dispatch" | "">("");
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [pendingAttachments, setPendingAttachments] = useState<PendingAttachment[]>([]);
  const [dragActive, setDragActive] = useState(false);
  const [toolRec, setToolRec] = useState<ToolRecommendation | null>(null);
  /** 新建流程中已落库的任务 ID：附件上传失败后重试时复用，避免重复建任务 */
  const [createdTaskId, setCreatedTaskId] = useState<string | null>(null);
  const [seeded, setSeeded] = useState(false);
  const submittingRef = useRef(false);
  const taskRevision = useRef<number>();
  const project = projects.find(p => p.id === projectId);
  const effectiveMode = autonomyMode ?? project?.mode ?? "smart";
  const saved = useSavedDraft({
    kind: "task", scope: task?.id ?? "new", enabled: open && seeded,
    title: title.trim() || "新建任务",
    value: { title, description, workDir, selectedDocs, selectedTags, employeeId, tool, autoRun,
      priority, verifyCmd, autoApprove, maxRetries, dependsOnIds, weak, projectId, autonomyMode,
      pendingAttachments, createdTaskId, scheduledAt, base: task?.updatedAt },
    empty: !task && !scheduledAt && !title && !description && !workDir && !selectedDocs.length && !selectedTags.length &&
      !employeeId && !dependsOnIds.length && !pendingAttachments.length && !verifyCmd && !projectId &&
      !autonomyMode && !autoRun && !autoApprove && !priority && !maxRetries && tool === defaultTool,
    restore: data => {
      if (task && data.base !== task.updatedAt) {
        notify("任务已变化，未覆盖新内容。原稿可在草稿箱查看。", "info");
        return false;
      }
      setTitle(data.title);
      setDescription(data.description);
      setWorkDir(data.workDir);
      setSelectedDocs(data.selectedDocs);
      setSelectedTags(data.selectedTags);
      setTool(data.tool);
      setAutoRun(data.autoRun);
      setEmployeeId(data.employeeId);
      setPriority(data.priority);
      setVerifyCmd(data.verifyCmd);
      setAutoApprove(data.autoApprove);
      setMaxRetries(data.maxRetries);
      setDependsOnIds(data.dependsOnIds);
      setWeak(data.weak);
      setProjectId(data.projectId);
      setMode(data.autonomyMode);
      setPendingAttachments(data.pendingAttachments);
      setCreatedTaskId(data.createdTaskId);
      setScheduledAt(data.scheduledAt ?? "");
      setShowAdvanced(!!(data.scheduledAt || data.priority || data.verifyCmd || data.maxRetries || data.autoApprove || data.dependsOnIds.length));
    },
  });

  useEffect(() => {
    if (!open) { setSeeded(false); return; }
    let cancelled = false;
    api
      .listEmployees(true)
      .then((list) => {
        if (!cancelled) setEmployees(list);
      })
      .catch(() => {
        if (!cancelled) setEmployees([]);
      });
    void projectsApi.list().then(list => {
      if (!cancelled) setProjects(list);
    }).catch(e => { if (!cancelled) notify(errText(e), "error"); });
    setProjectId(task?.projectId ?? "");
    setScheduledAt(task?.scheduledAt ?? "");
    setMode(task?.autonomyMode ?? null);
    setWeak(task?.weakDependsOn ?? []);
    setDepPage(0);
    setDepQuery("");
    setEmployeeQuery("");
    if (task) {
      setTitle(task.title);
      setDescription(task.description);
      setWorkDir(task.workDir ?? "");
      setSelectedDocs(task.contextDocIds);
      setSelectedTags(task.tags ?? []);
      setTool(task.assignedTool ?? "");
      setEmployeeId(task.employeeId ?? "");
      setAutoRun(task.autoRun);
      setPriority(task.priority ?? 0);
      setVerifyCmd(task.verifyCmd ?? "");
      setAutoApprove(task.autoApprove ?? false);
      setMaxRetries(task.maxRetries ?? 0);
      setDependsOnIds(task.dependsOn ?? []);
      setShowAdvanced(
        Boolean(
          task.scheduledAt || (task.priority ?? 0) > 0 ||
            task.verifyCmd ||
            task.autoApprove ||
            (task.maxRetries ?? 0) > 0 ||
            (task.dependsOn?.length ?? 0) > 0,
        ),
      );
      setAttachments(task.attachments ?? []);
    } else {
      setTitle("");
      setDescription("");
      setWorkDir("");
      setSelectedDocs([]);
      setSelectedTags([]);
      setTool(defaultTool);
      setEmployeeId("");
      setAutoRun(false);
      setPriority(0);
      setVerifyCmd("");
      setAutoApprove(false);
      setMaxRetries(0);
      setDependsOnIds([]);
      setShowAdvanced(false);
      setAttachments([]);
    }
    setSubmitting("");
    setPendingAttachments([]);
    setDragActive(false);
    setCreatedTaskId(null);
    taskRevision.current = task?.revision;
    setSeeded(true);
    return () => {
      cancelled = true;
    };
  }, [open, task, defaultTool, notify]);

  useEffect(() => {
    if (!open || !showAdvanced) return;
    let live = true;
    setDepLoading(true);
    const timer = window.setTimeout(() => {
      api.listTasks({ limit: 50, offset: depPage * 50, keyword: depQuery.trim() || undefined })
        .then(page => {
          if (!live) return;
          setDepTotal(page.total);
          setCandidateTasks(page.items.filter(t => t.id !== task?.id && t.id !== createdTaskId &&
            (t.projectId ?? "") === projectId));
        })
        .catch(e => {
          if (!live) return;
          setCandidateTasks([]);
          notify(errText(e), "error");
        })
        .finally(() => { if (live) setDepLoading(false); });
    }, depQuery ? 200 : 0);
    return () => { live = false; window.clearTimeout(timer); };
  }, [open, showAdvanced, depPage, depQuery, notify, task?.id, createdTaskId, projectId]);

  useEffect(() => {
    if (!open) return;
    let live = true;
    setVisibleDocs([]);
    setAllowedDocs(null);
    void Promise.all([projectsApi.documents(), projectsApi.grants()])
      .then(([docs, grants]) => {
        if (!live) return;
        const shared = new Map(grants.filter(g => g.projectId === projectId).map(g => [g.id, g.mode]));
        const ids = new Set(docs.filter(d => (d.projectId ?? "") === projectId || shared.has(d.id)).map(d => d.id));
        setAllowedDocs(ids);
        setVisibleDocs(documents.filter(doc => ids.has(doc.id)).map(doc => {
          const mode = shared.get(doc.id);
          return mode ? { ...doc, title: doc.title + (mode === "fixed" ? " · 固定版本" : " · 跟随更新") } : doc;
        }));
      })
      .catch(e => { if (live) notify(`核对文档权限失败：${errText(e)}`, "error"); });
    return () => { live = false; };
  }, [projectId, documents, open, notify]);

  // 根据工作目录与标签实时拉取司南工具智能路由推荐
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    api
      .recommendTool(workDir.trim() || null, selectedTags)
      .then((rec) => {
        if (!cancelled) setToolRec(rec);
      })
      .catch(() => {
        if (!cancelled) setToolRec(null);
      });
    return () => {
      cancelled = true;
    };
  }, [open, workDir, selectedTags]);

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

  /** 直接在描述框里 Ctrl+V：截图、复制的图片、复制的文件都会落到附件里；若同时带有纯文本则保留文本粘贴 */
  const handleDescriptionPaste = (event: ReactClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(event.clipboardData?.files ?? []);
    if (files.length === 0) return;
    const plainText = event.clipboardData?.getData("text/plain") ?? "";
    if (!plainText.trim()) {
      event.preventDefault();
    }
    void addBrowserFiles(files);
  };

  const handleDescriptionDrop = (event: ReactDragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragActive(false);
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
    if (
      !(await confirm({
        title: "删除附件",
        message: `删除附件「${attachment.name}」？`,
        danger: true,
      }))
    ) {
      return;
    }
    try {
      const updated = await api.deleteTaskAttachment(task.id, attachment.id);
      taskRevision.current = updated.revision;
      setAttachments(updated.attachments ?? []);
      notify("附件已删除", "success");
      onSaved();
    } catch (error) {
      notify(errText(error), "error");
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
    const result = await api.saveTaskAttachments(taskId, files);
    taskRevision.current = result.revision;
    setAttachments(result.attachments ?? []);
  };

  const selectedEmployee = employees.find(emp => emp.id === employeeId);
  const employeeOptions = employees.filter(emp => matchesEmployee(emp, employeeQuery));
  const suggestions = useMemo(() => recommendEmployees(employees, title + " " + description),
    [employees, title, description]);

  const assignEmployee = (nextId: string) => {
    setEmployeeId(nextId);
    setEmployeeQuery("");
    const chosen = employees.find(emp => emp.id === nextId);
    if (!chosen) return;
    if (chosen.runtimeMode === "cloud_llm") {
      if (bootstrap.tools.some(item => item.key === "cloud_llm")) setTool("cloud_llm");
    } else if (chosen.toolKey) {
      setTool(chosen.toolKey);
    }
    if (!workDir.trim() && chosen.defaultWorkDir) setWorkDir(chosen.defaultWorkDir);
    if (!verifyCmd.trim() && chosen.defaultVerifyCmd) setVerifyCmd(chosen.defaultVerifyCmd);
  };

  const toggleDependency = (id: string) => {
    if (dependsOnIds.includes(id)) {
      setDependsOnIds(prev => prev.filter(item => item !== id));
      setWeak(prev => prev.filter(item => item !== id));
    } else {
      setDependsOnIds(prev => [...prev, id]);
    }
  };

  const submit = async (dispatchNow: boolean) => {
    if (submittingRef.current) return;
    if (projectId && (!project || project.archived)) {
      notify("请重新选择可用项目", "error");
      return;
    }
    if (selectedDocs.some(id => !allowedDocs?.has(id))) {
      notify("请核对项目授权，移除无权使用的资料后再提交", "error");
      return;
    }
    if (!title.trim()) {
      notify("请填写任务标题", "error");
      return;
    }
    if (dispatchNow && !tool) {
      notify("请选择要派发的 AI 工具", "error");
      return;
    }
    if (workDir.trim()) rememberWorkDir(workDir);
    submittingRef.current = true;
    const finish = saved.submission();
    let finalId = task?.id ?? createdTaskId;
    let recorded = false;
    let uploaded = false;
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
        priority,
        dependsOn: dependsOnIds,
        scheduledAt: scheduledAt || null,
        weakDependsOn: weak.filter(id => dependsOnIds.includes(id)),
        autonomyMode,
        projectId: projectId || null,
        verifyCmd: verifyCmd.trim() || null,
        autoApprove,
        maxRetries,
        employeeId: employeeId || null,
      };
      const editingId = task?.id;
      // 附件完成前禁止巡检抢跑，所有后续步骤均绑定同一个任务。
      const safeInput = pendingAttachments.length ? { ...input, autoRun: false } : input;
      const result = finalId
        ? await api.updateTask(finalId, { ...safeInput, revision: taskRevision.current })
        : await api.createTask(safeInput);
      taskRevision.current = result.revision;
      finalId = result.id;
      recorded = true;
      await uploadPending(finalId);
      uploaded = true;
      if (pendingAttachments.length && autoRun) {
        await api.updateTask(finalId, { ...input, revision: taskRevision.current });
      }
      if (dispatchNow && !editingId) {
        try {
          await api.dispatchTask(finalId, tool);
        } catch (e) {
          finish();
          notify(`待办已保存，派发未确认，请在原任务查看状态：${errText(e)}`, "error");
          onSaved();
          onClose();
          return;
        }
      }
      finish();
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
      if (finalId && recorded) {
        if (!task) setCreatedTaskId(finalId);
        if (uploaded) setPendingAttachments([]);
        onSaved();
        notify(`任务已保存，${uploaded ? "自动执行设置" : "附件上传"}失败，请在原单重试：${errText(error)}`, "error");
      } else {
        notify(errText(error), "error");
      }
    } finally {
      submittingRef.current = false;
      setSubmitting("");
    }
  };

  return (
    <Modal
      open={open}
      onClose={() => { if (!submittingRef.current) onClose(); }}
      title={task ? "编辑任务" : "新建待办"}
      description="任务描述与勾选的文档会写入上下文文件；选择本地工作目录后，AI 可按任务检索并修改该目录内容"
      width="max-w-3xl"
      footer={
        <>
          <span role="status" className="mr-auto text-xs text-slate-500">{saved.status}</span>
          <SecondaryButton onClick={onClose} disabled={!!submitting}>取消</SecondaryButton>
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
                {createdTaskId ? "保存原待办" : "仅创建"}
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
                {createdTaskId ? "保存原待办并派发" : "创建并派发"}
              </PrimaryButton>
            </>
          )}
        </>
      }
    >
      <fieldset className="min-w-0 space-y-4" disabled={!!submitting}>
        {createdTaskId && <p className="rounded-lg bg-amber-50 p-2 text-xs text-amber-800">
          已保存待办 {createdTaskId}。继续提交将更新原单。
        </p>}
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

        <div className="grid grid-cols-2 gap-3">
          <Field label="所属项目">
            <select className={inputClass} value={projectId} disabled={!!task?.goalId}
              onChange={e => {
                const next = projects.find(p => p.id === e.target.value);
                if (!workDir || workDir === project?.workDir) setWorkDir(next?.workDir ?? "");
                setDepPage(0);
                setProjectId(e.target.value);
              }}>
              <option value="">临时任务（未归属）</option>
              {projects.filter(p => !p.archived || p.id === projectId).map(p =>
                <option value={p.id} key={p.id} disabled={p.archived}>{p.name}{p.archived ? "（已归档）" : ""}</option>)}
            </select>
          </Field>
          <Field label="自主执行策略">
            <select className={inputClass} value={autonomyMode ?? ""}
              onChange={e => setMode((e.target.value || null) as AutonomyMode | null)}>
              <option value="">继承{project ? "项目" : "默认"}（{{smart:"智能",conservative:"保守",autonomous:"高度自治"}[project?.mode ?? "smart"]}）</option>
              <option value="conservative">保守</option>
              <option value="smart">智能</option>
              <option value="autonomous">高度自治</option>
            </select>
          </Field>
        </div>
        {saved.status === "已恢复本机草稿" && pendingAttachments.some(a => a.path) &&
          <p className="text-xs text-amber-700">草稿中含本地文件引用，请在提交前核对文件是否仍然有效。失效项可移除后重新添加。</p>}
        {effectiveMode === "conservative" && <p className="text-xs text-amber-700">保守模式下，异常重试需人工确认。</p>}

        <WorkDirField
          value={workDir}
          onChange={setWorkDir}
          open={open}
          notify={notify}
        />

        <TagSelectorField
          tags={tags}
          selectedTags={selectedTags}
          onChange={setSelectedTags}
          onTagsChanged={onTagsChanged}
          open={open}
          notify={notify}
        />

        {allowedDocs && selectedDocs.some(id => !allowedDocs.has(id)) && (
          <div className="flex items-center justify-between gap-2 rounded-lg bg-amber-50 p-2 text-xs text-amber-800">
            切换项目或文档变更后，部分资料尚未授权。请在项目中共享或分配资料。
            <SecondaryButton onClick={() => setSelectedDocs(ids => ids.filter(id => allowedDocs.has(id)))}>移除未授权项</SecondaryButton>
          </div>
        )}
        <ContextDocsField
          documents={visibleDocs}
          selectedDocs={selectedDocs}
          onChange={setSelectedDocs}
          onDocumentsChanged={onDocumentsChanged}
          open={open}
          notify={notify}
        />

        {employees.length > 0 && (
          <div className="flex flex-wrap items-center gap-2">
            <input className={inputClass + " min-w-48 flex-1"} value={employeeQuery} type="search"
              aria-label="搜索可指派员工" placeholder="按岗位、姓名、技能或交付物找人"
              onChange={event => setEmployeeQuery(event.target.value)} />
            {employeeQuery ? (
              <span className="text-xs text-slate-500">匹配 {employeeOptions.length} 人</span>
            ) : !employeeId && suggestions.length > 0 && (
              <>
                <span className="text-xs text-slate-500">按任务关键词推荐</span>
                {suggestions.map(({ emp, hits }) => (
                  <button key={emp.id} type="button" onClick={() => assignEmployee(emp.id)}
                    title={employeeSummary(emp)} className="rounded-lg bg-indigo-50 px-2 py-1 text-xs text-indigo-700 hover:bg-indigo-100">
                    {emp.name} · {hits.slice(0, 2).join("、")}
                  </button>
                ))}
              </>
            )}
          </div>
        )}
        <div className="grid grid-cols-2 gap-4">
          <div className="min-w-0">
            <Field label="指派数字员工（可选）" hint="自动注入人设与技能 SOP">
              <select value={employeeId} onChange={event => assignEmployee(event.target.value)} className={inputClass}>
                <option value="">不指定数字员工</option>
                {employeeId && !employeeOptions.some(emp => emp.id === employeeId) && (
                  <option value={employeeId}>{selectedEmployee?.name || "原指派员工"}（保留当前选择）</option>
                )}
                {employeeOptions.map(emp => (
                  <option key={emp.id} value={emp.id}>
                    {emp.name}（@{emp.handle}）· {employeeSummary(emp)}
                  </option>
                ))}
              </select>
            </Field>
            {selectedEmployee && (
              <p className="mt-1 break-words text-xs leading-5 text-slate-500">
                {employeeSummary(selectedEmployee)}
                {selectedEmployee.profile?.boundaries && " · " + selectedEmployee.profile.boundaries}
              </p>
            )}
          </div>
          <Field label="执行工具">
            <select
              value={tool}
              onChange={(event) => setTool(event.target.value)}
              className={inputClass}
            >
              <option value="">暂不分配</option>
              {bootstrap.tools.some((item) => item.mode === "cloud") ? (
                <optgroup label="云端大模型（后台直跑 · 无需本地 CLI）">
                  {bootstrap.tools
                    .filter((item) => item.mode === "cloud")
                    .map((item) => (
                      <option key={item.key} value={item.key}>
                        {item.name}
                      </option>
                    ))}
                </optgroup>
              ) : null}
              <optgroup label="CLI（后台自动执行）">
                {bootstrap.tools
                  .filter((item) => item.mode === "cli")
                  .map((item) => (
                    <option key={item.key} value={item.key}>
                      {item.name}
                    </option>
                  ))}
              </optgroup>
              <optgroup label="桌面客户端（一键唤起 / 自动粘贴）">
                {bootstrap.tools
                  .filter((item) => item.mode === "desktop")
                  .map((item) => (
                    <option key={item.key} value={item.key}>
                      {item.name}
                      {item.autoPaste
                        ? item.autoSubmit
                          ? "（自动粘贴+发送）"
                          : "（自动粘贴）"
                        : ""}
                    </option>
                  ))}
              </optgroup>
            </select>
            {toolRec && toolRec.sampleCount > 0 ? (
              <div className="mt-1.5 flex items-center justify-between gap-2 rounded-lg bg-indigo-50/70 px-2 py-1 text-[10.5px] text-indigo-700">
                <span className="inline-flex min-w-0 items-center gap-1 truncate">
                  <Sparkles size={11} className="shrink-0" />
                  <span className="truncate">
                    推荐 {toolRec.toolName}（{toolRec.reason}）
                  </span>
                </span>
                {tool !== toolRec.toolKey ? (
                  <button
                    type="button"
                    onClick={() => setTool(toolRec.toolKey)}
                    className="shrink-0 rounded bg-indigo-600 px-1.5 py-0.5 text-[10px] font-medium text-white hover:bg-indigo-700"
                  >
                    采用
                  </button>
                ) : (
                  <span className="shrink-0 text-[10px] text-emerald-700">已选用</span>
                )}
              </div>
            ) : null}
          </Field>
          <div className="flex flex-col justify-end pb-2">
            <Toggle
              checked={autoRun}
              onChange={setAutoRun}
              label="允许主动巡检自动执行（未选工具时自动路由 CLI）"
            />
          </div>
        </div>

        <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3">
          <button
            type="button"
            onClick={() => setShowAdvanced((v) => !v)}
            className="flex w-full items-center justify-between text-left text-xs font-medium text-slate-700"
          >
            <span>高级自治设置（优先级 / 验收门禁 / 自愈重试 / 依赖链）</span>
            <span className="text-[11px] font-normal text-slate-400">
              {showAdvanced ? "收起" : "展开"}
            </span>
          </button>
          {showAdvanced ? (
            <div className="mt-3 space-y-3 border-t border-slate-200/80 pt-3">
              <div className="grid grid-cols-2 gap-4">
                <Field label="调度优先级">
                  <select
                    value={priority}
                    onChange={(event) => setPriority(Number(event.target.value))}
                    className={inputClass}
                  >
                    <option value={0}>普通</option>
                    <option value={1}>高优先</option>
                    <option value={2}>紧急（巡检优先派发）</option>
                  </select>
                </Field>
                <Field label="安全自动重试次数" hint="仅在工具未启动或云端限流且未产生副作用时生效。验收失败需在详情核对。">
                  <select
                    value={maxRetries}
                    onChange={(event) => setMaxRetries(Number(event.target.value))}
                    className={inputClass}
                  >
                    <option value={0}>不自动重试</option>
                    <option value={1}>最多重试 1 次</option>
                    <option value={2}>最多重试 2 次</option>
                    <option value={3}>最多重试 3 次</option>
                  </select>
                </Field>
              </div>
              <Field label="计划日期" hint="用于日历与时间轴，留空表示尚未排期">
                <input type="date" className={inputClass} value={scheduledAt} onChange={e => setScheduledAt(e.target.value)} />
              </Field>
              <Field label="自动验收门禁命令（可选，CLI 正常退出后在工作目录执行）">
                <input
                  value={verifyCmd}
                  onChange={(event) => setVerifyCmd(event.target.value)}
                  placeholder="例如：cargo test 或 npm run build"
                  className={inputClass}
                />
              </Field>
              <Field label="前置任务" hint="默认强依赖。弱依赖未完成时，也需人工确认才能提前执行。">
                <div className="space-y-2">
                  {dependsOnIds.length > 0 ? (
                    <div className="flex flex-wrap gap-1.5">
                      {dependsOnIds.map((depId) => {
                        const matched = candidateTasks.find((t) => t.id === depId);
                        return (
                          <span
                            key={depId}
                            className="inline-flex items-center gap-1 rounded-md bg-indigo-50 px-2 py-0.5 text-[11px] font-medium text-indigo-700 ring-1 ring-inset ring-indigo-200"
                          >
                            <span className="max-w-[240px] truncate">
                              {matched ? matched.title : depId}
                            </span>
                            <select className="rounded bg-white px-1 py-0.5" aria-label={`依赖类型 ${matched?.title ?? depId}`}
                              value={weak.includes(depId) ? "weak" : "strong"}
                              onChange={e => setWeak(e.target.value === "weak" ? [...weak, depId] : weak.filter(id => id !== depId))}>
                              <option value="strong">强依赖</option>
                              <option value="weak">弱依赖</option>
                            </select>
                            <button
                              type="button"
                              aria-label="移除前置任务"
                              onClick={() => toggleDependency(depId)}
                              className="rounded hover:bg-indigo-100"
                            >
                              <X size={11} />
                            </button>
                          </span>
                        );
                      })}
                    </div>
                  ) : null}
                  <div className="relative">
                    <Search
                      size={12}
                      className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-400"
                    />
                    <input
                      value={depQuery}
                      onChange={(event) => { setDepQuery(event.target.value); setDepPage(0); }}
                      placeholder="搜索已有任务标题或输入任务 ID…"
                      className={cn(inputClass, "pl-7 text-xs")}
                    />
                  </div>
                  <div className="max-h-36 space-y-1 overflow-y-auto rounded-lg border border-slate-200 bg-white p-1.5">
                    {depLoading ? <p className="p-2 text-xs text-slate-500">搜索中…</p> : candidateTasks.length === 0 ? (
                      <p className="px-2 py-1.5 text-[11px] text-slate-400">
                        没有匹配的可选前置任务
                      </p>
                    ) : (
                      candidateTasks.map((item) => {
                        const checked = dependsOnIds.includes(item.id);
                        return (
                          <button
                            key={item.id}
                            type="button"
                            onClick={() => toggleDependency(item.id)}
                            className={cn(
                              "flex w-full items-center justify-between gap-2 rounded-md px-2 py-1 text-left text-[11.5px] transition",
                              checked
                                ? "bg-indigo-50 text-indigo-800"
                                : "text-slate-700 hover:bg-slate-50",
                            )}
                          >
                            <span className="flex min-w-0 items-center gap-1.5">
                              <span
                                className={cn(
                                  "flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded border",
                                  checked
                                    ? "border-indigo-600 bg-indigo-600 text-white"
                                    : "border-slate-300 bg-white",
                                )}
                              >
                                {checked ? <Check size={10} /> : null}
                              </span>
                              <span className="truncate">{item.title}</span>
                            </span>
                            <span className="shrink-0 rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500">
                              {item.status}
                            </span>
                          </button>
                        );
                      })
                    )}
                  </div>
                  {(depTotal > 50 || depPage > 0) && <div className="flex items-center justify-end gap-2 text-xs">
                    <SecondaryButton disabled={!depPage || depLoading} onClick={() => setDepPage(p => p - 1)}>上一页</SecondaryButton>
                    第 {depPage + 1} 页
                    <SecondaryButton disabled={(depPage + 1) * 50 >= depTotal || depLoading} onClick={() => setDepPage(p => p + 1)}>下一页</SecondaryButton>
                  </div>}
                </div>
              </Field>
              <Toggle
                checked={autoApprove}
                onChange={setAutoApprove}
                label="验收通过后自动流转「已完成」（无需人工点击通过）"
              />
            </div>
          ) : null}
        </div>
      </fieldset>
    </Modal>
  );
}
