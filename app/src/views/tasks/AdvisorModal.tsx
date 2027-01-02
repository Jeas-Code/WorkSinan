import { useCallback, useEffect, useState } from "react";
import {
  Brain,
  Check,
  History,
  Loader2,
  Pencil,
  Plus,
  Sparkles,
  Trash2,
  UserCircle2,
  Wand2,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  Bootstrap,
  MemoryItem,
  ReflectionRun,
  ToastTone,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import {
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  textareaClass,
} from "../../components/ui";

type TabKey = "profile" | "memories" | "history";

const SCOPE_LABELS: Record<string, string> = {
  user_profile: "个人偏好",
  project: "项目约定",
  workflow: "避坑经验",
  tool_routing: "工具路由",
};

const PROFILE_TEMPLATE = `# 个人工作画像

## 核心职责与当前重点
- 

## 代码与文档交付偏好
- 先给清晰方案与影响范围，再动手改核心代码
- 输出结论优先，附带可验证的命令或证据

## 希望司南主动提醒的事项
- 会议中提到但超过 24h 未落地的待办
- 反复打回或停滞超过 5 天的任务
`;

export function AdvisorModal({
  open,
  onClose,
  bootstrap,
  notify,
  onChanged,
}: {
  open: boolean;
  onClose: () => void;
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
  onChanged: () => void;
}) {
  const [tab, setTab] = useState<TabKey>("memories");
  const [profileText, setProfileText] = useState("");
  const [profilePath, setProfilePath] = useState("");
  const [savingProfile, setSavingProfile] = useState(false);

  const [memories, setMemories] = useState<MemoryItem[]>([]);
  const [runs, setRuns] = useState<ReflectionRun[]>([]);
  const [loading, setLoading] = useState(false);

  const [newScope, setNewScope] = useState("workflow");
  const [newCategory, setNewCategory] = useState("避坑经验");
  const [newScopeKey, setNewScopeKey] = useState("");
  const [newContent, setNewContent] = useState("");
  const [adding, setAdding] = useState(false);
  const [statusFilter, setStatusFilter] = useState<"all" | "pending_confirm" | "active" | "archived">("all");
  const [consolidating, setConsolidating] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingContent, setEditingContent] = useState("");

  const [reflectTool, setReflectTool] = useState("");
  const [triggeringReflect, setTriggeringReflect] = useState(false);

  const loadAll = useCallback(async () => {
    setLoading(true);
    try {
      const [prof, mems, hist] = await Promise.all([
        api.getUserProfileMemory(),
        api.listMemoryItems(null, null, 100),
        api.listReflectionRuns(20),
      ]);
      setProfileText(prof.content);
      setProfilePath(prof.path);
      setMemories(mems);
      setRuns(hist);
    } catch (error) {
      notify(`读取司南记忆失败：${errText(error)}`, "error");
    } finally {
      setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    if (open) {
      void loadAll();
    }
  }, [open, loadAll]);

  const handleSaveProfile = async () => {
    setSavingProfile(true);
    try {
      await api.saveUserProfileMemory(profileText);
      notify("个人工作画像已保存，后续任务派发将自动注入", "success");
      onChanged();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingProfile(false);
    }
  };

  const handleAddMemory = async () => {
    if (!newContent.trim()) {
      notify("请填写记忆内容", "error");
      return;
    }
    setAdding(true);
    try {
      await api.saveMemoryItem({
        scope: newScope,
        scopeKey: newScopeKey.trim() || null,
        category: newCategory.trim() || "经验",
        content: newContent.trim(),
        status: "active",
      });
      setNewContent("");
      setNewScopeKey("");
      notify("已写入长期记忆库", "success");
      await loadAll();
      onChanged();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setAdding(false);
    }
  };

  const handleConfirm = async (id: string) => {
    try {
      await api.confirmMemoryItem(id);
      notify("已确认生效，后续派发任务时将自动召回", "success");
      await loadAll();
      onChanged();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleDelete = async (id: string) => {
    try {
      await api.deleteMemoryItem(id);
      notify("已删除该记忆条目", "success");
      await loadAll();
      onChanged();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleConsolidate = async () => {
    setConsolidating(true);
    try {
      const res = await api.consolidateMemories();
      notify(
        `记忆整理完成：合并重复 ${res.mergedCount} 条，归档陈旧 ${res.archivedStaleCount} 条，当前生效 ${res.activeRemaining} 条`,
        res.mergedCount + res.archivedStaleCount > 0 ? "success" : "info",
      );
      await loadAll();
      onChanged();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setConsolidating(false);
    }
  };

  const handleSaveEdit = async (item: MemoryItem) => {
    if (!editingContent.trim()) return;
    try {
      await api.saveMemoryItem({
        id: item.id,
        scope: item.scope,
        scopeKey: item.scopeKey,
        category: item.category,
        content: editingContent.trim(),
        status: item.status,
      });
      setEditingId(null);
      setEditingContent("");
      notify("记忆条目已更新", "success");
      await loadAll();
      onChanged();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleTriggerReflect = async () => {
    setTriggeringReflect(true);
    try {
      const task = await api.triggerAiReflection(reflectTool || null);
      notify(`已创建增量 AI 复盘任务「${task.title}」`, "success");
      await loadAll();
      onChanged();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setTriggeringReflect(false);
    }
  };

  const pendingCount = memories.filter((m) => m.status === "pending_confirm").length;

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="司南成长与长期记忆"
      description="所有 AI 提炼的个人偏好、避坑教训与复盘记录均本地存储、透明可控"
      width="max-w-3xl"
      footer={<SecondaryButton onClick={onClose}>关闭</SecondaryButton>}
    >
      <div className="space-y-4">
        <div className="flex items-center gap-1 rounded-xl bg-slate-100 p-1">
          <button
            type="button"
            onClick={() => setTab("memories")}
            className={cn(
              "flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-1.5 text-xs transition",
              tab === "memories"
                ? "bg-white font-medium text-slate-900 shadow-sm"
                : "text-slate-500 hover:text-slate-700",
            )}
          >
            <Brain size={13} />
            结构化记忆库
            {pendingCount > 0 ? (
              <span className="rounded-full bg-amber-100 px-1.5 py-0.5 text-[10px] font-semibold text-amber-800">
                {pendingCount} 待确认
              </span>
            ) : null}
          </button>
          <button
            type="button"
            onClick={() => setTab("profile")}
            className={cn(
              "flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-1.5 text-xs transition",
              tab === "profile"
                ? "bg-white font-medium text-slate-900 shadow-sm"
                : "text-slate-500 hover:text-slate-700",
            )}
          >
            <UserCircle2 size={13} />
            个人工作画像
          </button>
          <button
            type="button"
            onClick={() => setTab("history")}
            className={cn(
              "flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-1.5 text-xs transition",
              tab === "history"
                ? "bg-white font-medium text-slate-900 shadow-sm"
                : "text-slate-500 hover:text-slate-700",
            )}
          >
            <History size={13} />
            复盘与进化日志
          </button>
        </div>

        {loading ? (
          <div className="flex justify-center py-12 text-slate-400">
            <Loader2 className="animate-spin" size={20} />
          </div>
        ) : tab === "profile" ? (
          <div className="space-y-3">
            <div className="flex items-center justify-between gap-2 text-[11px] text-slate-500">
              <span className="truncate" title={profilePath}>
                文件位置：{profilePath || "data/memories/_user_profile.md"}
              </span>
              {!profileText.trim() ? (
                <button
                  type="button"
                  onClick={() => setProfileText(PROFILE_TEMPLATE)}
                  className="shrink-0 font-medium text-indigo-600 hover:text-indigo-700"
                >
                  填入推荐模板
                </button>
              ) : null}
            </div>
            <textarea
              value={profileText}
              onChange={(e) => setProfileText(e.target.value)}
              rows={12}
              placeholder="写下你的核心职责、技术/文档偏好、常见约束；派发任务时司南会自动注入上下文（上限 1500 字）…"
              className={cn(textareaClass, "font-mono text-xs")}
            />
            <div className="flex justify-end">
              <PrimaryButton
                onClick={() => void handleSaveProfile()}
                disabled={savingProfile}
              >
                {savingProfile ? <Loader2 size={13} className="animate-spin" /> : null}
                保存个人工作画像
              </PrimaryButton>
            </div>
          </div>
        ) : tab === "memories" ? (
          <div className="space-y-4">
            <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3 space-y-2.5">
              <div className="grid grid-cols-3 gap-2">
                <select
                  value={newScope}
                  onChange={(e) => setNewScope(e.target.value)}
                  className={inputClass}
                >
                  <option value="workflow">避坑经验 / 工作流</option>
                  <option value="user_profile">个人偏好</option>
                  <option value="project">项目约定</option>
                  <option value="tool_routing">工具路由</option>
                </select>
                <input
                  value={newCategory}
                  onChange={(e) => setNewCategory(e.target.value)}
                  placeholder="分类（如 财务规范 / 代码风格）"
                  className={inputClass}
                />
                <input
                  value={newScopeKey}
                  onChange={(e) => setNewScopeKey(e.target.value)}
                  placeholder="适用标签或目录（可选）"
                  className={inputClass}
                />
              </div>
              <div className="flex gap-2">
                <input
                  value={newContent}
                  onChange={(e) => setNewContent(e.target.value)}
                  placeholder="记录一条长期规则或避坑经验，后续相关任务派发时自动召回…"
                  className={cn(inputClass, "flex-1")}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void handleAddMemory();
                  }}
                />
                <PrimaryButton onClick={() => void handleAddMemory()} disabled={adding}>
                  {adding ? <Loader2 size={13} className="animate-spin" /> : <Plus size={13} />}
                  添加
                </PrimaryButton>
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-1">
                {([
                  ["all", "全部"],
                  ["pending_confirm", "待确认"],
                  ["active", "已生效"],
                  ["archived", "已归档"],
                ] as const).map(([key, label]) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => setStatusFilter(key)}
                    className={cn(
                      "rounded-md px-2 py-1 text-[11px] transition",
                      statusFilter === key
                        ? "bg-slate-900 font-medium text-white"
                        : "bg-slate-100 text-slate-600 hover:bg-slate-200",
                    )}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <SecondaryButton
                onClick={() => void handleConsolidate()}
                disabled={consolidating}
                className="px-2.5 py-1 text-[11px]"
              >
                {consolidating ? (
                  <Loader2 size={11} className="animate-spin" />
                ) : (
                  <Wand2 size={11} />
                )}
                一键整理去重
              </SecondaryButton>
            </div>

            {(() => {
              const visible = memories.filter((m) =>
                statusFilter === "all" ? m.status !== "archived" : m.status === statusFilter,
              );
              if (visible.length === 0) {
                return (
                  <p className="py-8 text-center text-xs text-slate-400">
                    当前筛选下暂无记忆。当任务被打回、失败或新会议入库后，司南会自动沉淀经验到这里。
                  </p>
                );
              }
              return (
                <div className="max-h-[320px] space-y-2 overflow-y-auto pr-1">
                  {visible.map((item) => (
                    <div
                      key={item.id}
                      className={cn(
                        "rounded-xl border p-3 text-xs",
                        item.status === "pending_confirm"
                          ? "border-amber-200 bg-amber-50/60"
                          : item.status === "archived"
                            ? "border-slate-200 bg-slate-50/60 opacity-75"
                            : "border-slate-200 bg-white",
                      )}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] font-medium text-indigo-700">
                              {SCOPE_LABELS[item.scope] ?? item.scope}
                            </span>
                            <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-600">
                              {item.category}
                            </span>
                            {item.scopeKey ? (
                              <span className="max-w-[14rem] truncate rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500">
                                {item.scopeKey}
                              </span>
                            ) : null}
                            {item.status === "pending_confirm" ? (
                              <span className="rounded bg-amber-200/80 px-1.5 py-0.5 text-[10px] font-medium text-amber-900">
                                待确认生效
                              </span>
                            ) : null}
                          </div>
                          {editingId === item.id ? (
                            <div className="flex items-center gap-1.5 pt-1">
                              <input
                                value={editingContent}
                                onChange={(e) => setEditingContent(e.target.value)}
                                className={cn(inputClass, "h-7 flex-1 py-1 text-xs")}
                                onKeyDown={(e) => {
                                  if (e.key === "Enter") void handleSaveEdit(item);
                                }}
                              />
                              <button
                                type="button"
                                onClick={() => void handleSaveEdit(item)}
                                className="rounded bg-indigo-600 px-2 py-1 text-[10.5px] font-medium text-white hover:bg-indigo-700"
                              >
                                保存
                              </button>
                              <button
                                type="button"
                                onClick={() => setEditingId(null)}
                                className="rounded bg-slate-200 px-2 py-1 text-[10.5px] text-slate-600 hover:bg-slate-300"
                              >
                                取消
                              </button>
                            </div>
                          ) : (
                            <p className="leading-5 text-slate-700">{item.content}</p>
                          )}
                          <p className="text-[10px] text-slate-400">
                            更新于 {item.updatedAt} · 置信度 {Math.round(item.confidence * 100)}% · 已自动召回 {item.hitCount} 次
                            {item.lastHitAt ? ` · 最近命中 ${item.lastHitAt}` : ""}
                          </p>
                        </div>
                        <div className="flex shrink-0 items-center gap-1">
                          {item.status === "pending_confirm" ? (
                            <button
                              type="button"
                              onClick={() => void handleConfirm(item.id)}
                              className="inline-flex items-center gap-1 rounded-md bg-emerald-600 px-2 py-1 text-[10.5px] font-medium text-white hover:bg-emerald-700"
                            >
                              <Check size={11} /> 确认
                            </button>
                          ) : null}
                          <button
                            type="button"
                            onClick={() => {
                              setEditingId(item.id);
                              setEditingContent(item.content);
                            }}
                            className="rounded-md p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-700"
                            title="编辑"
                          >
                            <Pencil size={12} />
                          </button>
                          <button
                            type="button"
                            onClick={() => void handleDelete(item.id)}
                            className="rounded-md p-1 text-slate-400 hover:bg-rose-50 hover:text-rose-500"
                            title="删除"
                          >
                            <Trash2 size={13} />
                          </button>
                        </div>
                      </div>
                    </div>
                  ))}
                </div>
              );
            })()}
          </div>
        ) : (
          <div className="space-y-4">
            <div className="flex flex-wrap items-end gap-2 rounded-xl border border-indigo-100 bg-indigo-50/50 p-3">
              <div className="min-w-[180px] flex-1">
                <Field label="选择执行增量 AI 复盘的 CLI 工具（留空自动路由）">
                  <select
                    value={reflectTool}
                    onChange={(e) => setReflectTool(e.target.value)}
                    className={inputClass}
                  >
                    <option value="">自动路由可用 CLI</option>
                    {bootstrap.tools
                      .filter((t) => t.mode === "cli")
                      .map((t) => (
                        <option key={t.key} value={t.key}>
                          {t.name}
                        </option>
                      ))}
                  </select>
                </Field>
              </div>
              <PrimaryButton
                onClick={() => void handleTriggerReflect()}
                disabled={triggeringReflect}
              >
                {triggeringReflect ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Sparkles size={13} />
                )}
                发起 AI 深度复盘
              </PrimaryButton>
            </div>

            {runs.length === 0 ? (
              <p className="py-8 text-center text-xs text-slate-400">
                暂无复盘记录。点击简报栏「立即体检」或上方「发起 AI 深度复盘」开始第一次进化。
              </p>
            ) : (
              <div className="max-h-[300px] space-y-2 overflow-y-auto pr-1">
                {runs.map((run) => (
                  <div
                    key={run.id}
                    className="flex items-center justify-between gap-3 rounded-xl border border-slate-200 bg-white px-3 py-2 text-xs"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] font-medium text-slate-600">
                          {run.kind === "rule_scan"
                            ? "规则体检"
                            : run.kind === "ai_reflect"
                              ? "AI 深度复盘"
                              : run.kind === "cloud_reflect"
                                ? "云端深度复盘"
                                : run.kind === "memory_consolidate"
                                  ? "记忆整理"
                                  : run.kind === "embedding_sync"
                                    ? "向量同步"
                                    : "MCP 写入"}
                        </span>
                        <span className="truncate text-slate-700">{run.summary}</span>
                      </div>
                      <p className="mt-0.5 text-[10px] text-slate-400">
                        {run.createdAt} · 新增建议 {run.insightsCreated} · 记忆更新 {run.memoriesUpdated}
                      </p>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </Modal>
  );
}
