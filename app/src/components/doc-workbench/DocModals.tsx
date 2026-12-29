import { linkFor, type LinkedTodo } from "../../lib/meetingTodos";
import { useEffect, useState } from "react";
import {
  AlertTriangle,
  Brain,
  CheckSquare,
  CopyCheck,
  FilePlus2,
  Loader2,
  Plus,
  RotateCcw,
  Sparkles,
  Trash2,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  Bootstrap,
  DocumentVersion,
  DuplicateScanResult,
  MeetingDistillResult,
  ToastTone,
  TodoItem,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import {
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  Toggle,
} from "../ui";
import { useConfirm } from "../../lib/confirm";

export function CreateDocModal({
  open,
  label,
  creating,
  title,
  tags,
  onTitleChange,
  onTagsChange,
  onClose,
  onSubmit,
}: {
  open: boolean;
  label: string;
  creating: boolean;
  title: string;
  tags: string;
  onTitleChange: (value: string) => void;
  onTagsChange: (value: string) => void;
  onClose: () => void;
  onSubmit: () => void;
}) {
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={label}
      description="文档会以纯 Markdown + YAML Frontmatter 保存到工作区"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          <PrimaryButton onClick={onSubmit} disabled={creating}>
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
            value={title}
            onChange={(event) => onTitleChange(event.target.value)}
            placeholder="例如：2026-12-04 需求评审会"
            className={inputClass}
          />
        </Field>
        <Field label="标签" hint="使用逗号分隔">
          <input
            value={tags}
            onChange={(event) => onTagsChange(event.target.value)}
            placeholder="会议, 需求, WorkSinan"
            className={inputClass}
          />
        </Field>
      </div>
    </Modal>
  );
}

export function ExtractTodosModal({
  links,
  onMarkCompleted,
  open,
  bootstrap,
  todos,
  checked,
  tool,
  autoRun,
  submitting,
  onToggle,
  onToolChange,
  onAutoRunChange,
  onClose,
  onSubmit,
}: {
  open: boolean;
  bootstrap: Bootstrap;
  todos: TodoItem[];
  links: LinkedTodo[];
  onMarkCompleted: () => void;
  checked: number[];
  tool: string;
  autoRun: boolean;
  submitting: boolean;
  onToggle: (index: number) => void;
  onToolChange: (value: string) => void;
  onAutoRunChange: (value: boolean) => void;
  onClose: () => void;
  onSubmit: () => void;
}) {
  return (
    <Modal
      open={open}
      onClose={onClose}
      title="提取会议待办"
      description="勾选需要转为任务的待办项，会议文件会自动挂载为上下文"
      footer={
        <>
          {links.some(link => link.status === "done") &&
            <SecondaryButton disabled={submitting} onClick={onMarkCompleted}>勾选全部已完成项</SecondaryButton>}
          <SecondaryButton onClick={onClose} disabled={submitting}>取消</SecondaryButton>
          <PrimaryButton
            onClick={onSubmit}
            disabled={submitting || checked.length === 0}
          >
            {submitting ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <CheckSquare size={13} />
            )}
            创建 {checked.length} 个任务
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-4">
        <div className="max-h-64 space-y-1.5 overflow-y-auto rounded-xl border border-slate-200 p-2">
          {todos.map((item, index) => {
            const isChecked = checked.includes(index);
            const linked = linkFor(item, links);
            return (
              <label
                key={`${item.line}-${index}`}
                className={cn(
                  "flex cursor-pointer items-start gap-2.5 rounded-lg px-2.5 py-2 transition",
                  isChecked ? "bg-indigo-50/70" : "hover:bg-slate-50",
                )}
              >
                <input
                  type="checkbox"
                  checked={isChecked}
                  disabled={!!linked || submitting}
                  onChange={() => onToggle(index)}
                  className="mt-0.5 accent-indigo-600"
                />
                <span className="flex-1 text-xs leading-5 text-slate-700">{item.text}</span>
                {linked && <span className="text-xs text-slate-500" title={linked.taskId}>
                  {linked.status === "done" ? "已完成" : "已关联"} · {linked.taskId.slice(0, 8)}
                </span>}
                <span className="text-[10px] text-slate-400">L{item.line}</span>
              </label>
            );
          })}
        </div>
        <div className="grid grid-cols-2 gap-4">
          <Field label="执行工具">
            <select
              value={tool}
              onChange={(event) => onToolChange(event.target.value)}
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
              <optgroup label="桌面客户端">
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
          <div className="flex items-end pb-2">
            <Toggle
              checked={autoRun}
              onChange={onAutoRunChange}
              label="允许主动巡检自动执行"
            />
          </div>
        </div>
      </div>
    </Modal>
  );
}

export function RenameModal({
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

export function TagsModal({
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

export function VersionsModal({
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
  const confirm = useConfirm();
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
    if (
      !(await confirm({
        title: "恢复历史版本",
        message: `确定恢复到 ${version.createdAt} 的版本吗？当前内容会先存为一份历史。`,
      }))
    )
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

export function DistillMeetingModal({
  open,
  docTitle,
  docId,
  bootstrap,
  result,
  onClose,
  onInsertSummary,
  notify,
}: {
  open: boolean;
  docTitle: string;
  docId: string;
  bootstrap: Bootstrap;
  result: MeetingDistillResult | null;
  onClose: () => void;
  onInsertSummary: (markdownBlock: string) => void;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [selectedDecisions, setSelectedDecisions] = useState<number[]>([]);
  const [selectedActions, setSelectedActions] = useState<number[]>([]);
  const [tool, setTool] = useState(
    bootstrap.tools.find((item) => item.mode === "cli")?.key ?? "",
  );
  const [autoRun, setAutoRun] = useState(false);
  const [savingMemories, setSavingMemories] = useState(false);
  const [creatingTasks, setCreatingTasks] = useState(false);

  useEffect(() => {
    if (!result) return;
    setSelectedDecisions(result.decisions.map((_, idx) => idx));
    setSelectedActions(result.actionItems.map((_, idx) => idx));
  }, [result]);

  if (!result) return null;

  const handleSaveMemories = async () => {
    const picked = result.decisions.filter((_, idx) => selectedDecisions.includes(idx));
    if (picked.length === 0) return;
    setSavingMemories(true);
    try {
      for (const decision of picked) {
        await api.saveMemoryItem({
          scope: "workflow",
          category: "会议决策",
          content: `会议《${docTitle}》决策：${decision}`,
          status: "active",
        });
      }
      notify(`已将 ${picked.length} 条会议决策沉淀为长期记忆`, "success");
    } catch (error) {
      notify(`沉淀记忆失败：${errText(error)}`, "error");
    } finally {
      setSavingMemories(false);
    }
  };

  const handleCreateTasks = async () => {
    const picked = result.actionItems.filter((_, idx) => selectedActions.includes(idx));
    if (picked.length === 0) return;
    setCreatingTasks(true);
    try {
      const created = await api.createTasksFromTodos(
        picked.map((item) => ({
          title: item.title,
          description: item.description || `源自会议《${docTitle}》智能提炼`,
          contextDocIds: [docId],
          assignedTool: tool || null,
          autoRun,
          priority: item.priority,
          tags: item.tags.length > 0 ? item.tags : ["会议待办"],
        })),
      );
      notify(`已批量创建 ${created.length} 个任务并挂载当前会议上下文`, "success");
      onClose();
    } catch (error) {
      notify(`创建任务失败：${errText(error)}`, "error");
    } finally {
      setCreatingTasks(false);
    }
  };

  const handleInsertBlock = () => {
    const lines: string[] = ["## 智能纪要提炼", ""];
    if (result.summary) {
      lines.push(`> **核心结论**：${result.summary}`, "");
    }
    if (result.decisions.length > 0) {
      lines.push("### 关键决策");
      for (const d of result.decisions) lines.push(`- ${d}`);
      lines.push("");
    }
    if (result.risks.length > 0) {
      lines.push("### 风险与卡点");
      for (const r of result.risks) lines.push(`- ${r}`);
      lines.push("");
    }
    onInsertSummary(lines.join("\n"));
    notify("已插入纪要摘要块（请记得保存文档）", "success");
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="会议纪要智能提炼"
      description={
        result.mode === "cloud_llm"
          ? "由云端模型结构化提炼，可一键沉淀长期记忆或批量生成可执行待办"
          : "由零 Token 离线规则引擎提炼（配置云端模型后可获得更深语义归纳）"
      }
      width="max-w-2xl"
      footer={
        <div className="flex w-full flex-wrap items-center justify-between gap-2">
          <SecondaryButton onClick={handleInsertBlock}>
            <FilePlus2 size={13} /> 插入纪要摘要
          </SecondaryButton>
          <div className="flex items-center gap-2">
            {result.decisions.length > 0 ? (
              <SecondaryButton
                onClick={() => void handleSaveMemories()}
                disabled={savingMemories || selectedDecisions.length === 0}
              >
                {savingMemories ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Brain size={13} className="text-violet-500" />
                )}
                沉淀 {selectedDecisions.length} 条记忆
              </SecondaryButton>
            ) : null}
            <PrimaryButton
              onClick={() => void handleCreateTasks()}
              disabled={creatingTasks || selectedActions.length === 0}
            >
              {creatingTasks ? (
                <Loader2 size={13} className="animate-spin" />
              ) : (
                <CheckSquare size={13} />
              )}
              创建 {selectedActions.length} 个任务
            </PrimaryButton>
          </div>
        </div>
      }
    >
      <div className="max-h-[62vh] space-y-4 overflow-y-auto pr-1">
        <div className="flex items-center gap-2">
          <span
            className={cn(
              "inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11px] font-medium",
              result.mode === "cloud_llm"
                ? "bg-indigo-50 text-indigo-700"
                : "bg-slate-100 text-slate-600",
            )}
          >
            <Sparkles size={11} />
            {result.mode === "cloud_llm" ? "云端 AI 提炼" : "离线规则提炼"}
          </span>
        </div>

        {result.summary ? (
          <div className="rounded-xl border border-indigo-100 bg-indigo-50/40 p-3 text-xs leading-5 text-slate-700">
            <p className="mb-1 text-[11px] font-semibold text-indigo-700">核心结论</p>
            <p>{result.summary}</p>
          </div>
        ) : null}

        {result.decisions.length > 0 ? (
          <div>
            <p className="mb-1.5 text-xs font-medium text-slate-700">
              关键决策（勾选可一键沉淀至司南长期记忆）
            </p>
            <div className="space-y-1.5 rounded-xl border border-slate-200 p-2">
              {result.decisions.map((decision, idx) => {
                const checked = selectedDecisions.includes(idx);
                return (
                  <label
                    key={idx}
                    className={cn(
                      "flex cursor-pointer items-start gap-2 rounded-lg px-2.5 py-1.5 text-xs",
                      checked ? "bg-violet-50/70 text-slate-800" : "text-slate-600 hover:bg-slate-50",
                    )}
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={() =>
                        setSelectedDecisions((prev) =>
                          prev.includes(idx) ? prev.filter((i) => i !== idx) : [...prev, idx],
                        )
                      }
                      className="mt-0.5 accent-violet-600"
                    />
                    <span className="leading-5">{decision}</span>
                  </label>
                );
              })}
            </div>
          </div>
        ) : null}

        {result.risks.length > 0 ? (
          <div className="rounded-xl border border-amber-200 bg-amber-50/50 p-3">
            <p className="mb-1.5 flex items-center gap-1.5 text-xs font-medium text-amber-800">
              <AlertTriangle size={13} /> 识别到的风险与卡点
            </p>
            <ul className="list-disc space-y-1 pl-4 text-xs leading-5 text-amber-900/85">
              {result.risks.map((risk, idx) => (
                <li key={idx}>{risk}</li>
              ))}
            </ul>
          </div>
        ) : null}

        <div>
          <p className="mb-1.5 text-xs font-medium text-slate-700">
            可执行行动项（{result.actionItems.length} 条）
          </p>
          {result.actionItems.length === 0 ? (
            <p className="rounded-xl border border-dashed border-slate-200 px-3 py-4 text-center text-xs text-slate-400">
              本次未识别到明确行动项
            </p>
          ) : (
            <div className="space-y-1.5 rounded-xl border border-slate-200 p-2">
              {result.actionItems.map((item, idx) => {
                const checked = selectedActions.includes(idx);
                return (
                  <label
                    key={idx}
                    className={cn(
                      "flex cursor-pointer items-start gap-2.5 rounded-lg px-2.5 py-2 transition",
                      checked ? "bg-indigo-50/70" : "hover:bg-slate-50",
                    )}
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={() =>
                        setSelectedActions((prev) =>
                          prev.includes(idx) ? prev.filter((i) => i !== idx) : [...prev, idx],
                        )
                      }
                      className="mt-0.5 accent-indigo-600"
                    />
                    <div className="min-w-0 flex-1">
                      <p className="text-xs font-medium text-slate-800">{item.title}</p>
                      {item.description ? (
                        <p className="mt-0.5 text-[11px] text-slate-500">{item.description}</p>
                      ) : null}
                    </div>
                  </label>
                );
              })}
            </div>
          )}
        </div>

        {result.actionItems.length > 0 ? (
          <div className="grid grid-cols-2 gap-4">
            <Field label="默认执行工具">
              <select
                value={tool}
                onChange={(event) => setTool(event.target.value)}
                className={inputClass}
              >
                <option value="">自动路由（按历史表现推荐）</option>
                <optgroup label="CLI（后台自动执行）">
                  {bootstrap.tools
                    .filter((item) => item.mode === "cli")
                    .map((item) => (
                      <option key={item.key} value={item.key}>
                        {item.name}
                      </option>
                    ))}
                </optgroup>
                <optgroup label="桌面客户端">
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
            <div className="flex items-end pb-2">
              <Toggle
                checked={autoRun}
                onChange={setAutoRun}
                label="允许主动巡检自动执行"
              />
            </div>
          </div>
        ) : null}
      </div>
    </Modal>
  );
}

function formatFileBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

export function DeduplicateModal({
  open,
  scan,
  cleaning,
  onClose,
  onConfirm,
}: {
  open: boolean;
  scan: DuplicateScanResult | null;
  cleaning: boolean;
  onClose: () => void;
  onConfirm: (relPaths: string[]) => void;
}) {
  const [selected, setSelected] = useState<string[]>([]);

  useEffect(() => {
    if (!open || !scan) {
      setSelected([]);
      return;
    }
    const defaults = scan.groups.flatMap((group) =>
      group.items.filter((item) => !item.keep).map((item) => item.relPath),
    );
    setSelected(defaults);
  }, [open, scan]);

  if (!open || !scan) return null;

  const togglePath = (relPath: string) => {
    setSelected((prev) =>
      prev.includes(relPath) ? prev.filter((p) => p !== relPath) : [...prev, relPath],
    );
  };

  const allRemovable = scan.groups.flatMap((group) =>
    group.items.filter((item) => !item.keep).map((item) => item.relPath),
  );

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="文件去重"
      description={`共扫描 ${scan.totalScanned} 篇文档，发现 ${scan.groups.length} 组重复（建议清理 ${scan.removableCount} 篇，清理后会安全移入 Trash 可随时恢复）`}
      width="max-w-2xl"
      footer={
        <>
          <SecondaryButton onClick={onClose} disabled={cleaning}>
            取消
          </SecondaryButton>
          <PrimaryButton
            onClick={() => onConfirm(selected)}
            disabled={cleaning || selected.length === 0}
          >
            {cleaning ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <Trash2 size={14} />
            )}
            清理选中的 {selected.length} 篇重复文档
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-4">
        <div className="flex items-center justify-between text-xs text-slate-500">
          <span className="inline-flex items-center gap-1.5">
            <CopyCheck size={14} className="text-indigo-600" />
            每组默认保留最早/最规范的 1 份，勾选其余冗余副本
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => setSelected(allRemovable)}
              className="text-indigo-600 hover:underline"
            >
              全选建议项
            </button>
            <span className="text-slate-300">|</span>
            <button
              type="button"
              onClick={() => setSelected([])}
              className="text-slate-500 hover:underline"
            >
              清空选择
            </button>
          </div>
        </div>

        <div className="max-h-[420px] space-y-3 overflow-y-auto pr-1">
          {scan.groups.map((group) => (
            <div
              key={group.key}
              className="rounded-xl border border-slate-200 bg-slate-50/60 p-3"
            >
              <div className="mb-2 flex items-center justify-between gap-2">
                <span className="text-xs font-medium text-slate-800">
                  {group.items[0]?.title ?? "重复文档组"}
                </span>
                <span className="rounded-full bg-amber-50 px-2 py-0.5 text-[10.5px] font-medium text-amber-700 ring-1 ring-inset ring-amber-200">
                  {group.reason} · 共 {group.items.length} 份
                </span>
              </div>
              <div className="space-y-1.5">
                {group.items.map((item) => {
                  const checked = selected.includes(item.relPath);
                  return (
                    <label
                      key={item.relPath}
                      className={cn(
                        "flex items-start gap-2.5 rounded-lg border px-2.5 py-2 text-xs transition",
                        item.keep
                          ? "border-emerald-200 bg-emerald-50/50"
                          : checked
                            ? "cursor-pointer border-rose-200 bg-rose-50/40"
                            : "cursor-pointer border-slate-200 bg-white hover:border-slate-300",
                      )}
                    >
                      {item.keep ? (
                        <span className="mt-0.5 shrink-0 rounded bg-emerald-100 px-1.5 py-0.5 text-[10px] font-medium text-emerald-700">
                          保留
                        </span>
                      ) : (
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => togglePath(item.relPath)}
                          className="mt-0.5 accent-rose-600"
                        />
                      )}
                      <div className="min-w-0 flex-1">
                        <p className="truncate font-medium text-slate-800">{item.title}</p>
                        <p className="mt-0.5 truncate font-mono text-[10.5px] text-slate-400">
                          {item.relPath} · {formatFileBytes(item.sizeBytes)}
                          {item.updatedAt ? ` · ${item.updatedAt}` : ""}
                        </p>
                      </div>
                    </label>
                  );
                })}
              </div>
            </div>
          ))}
        </div>
      </div>
    </Modal>
  );
}
