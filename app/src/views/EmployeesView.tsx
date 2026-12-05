import { useCallback, useEffect, useMemo, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  Bot,
  FolderOpen,
  Pencil,
  Plus,
  RotateCcw,
  Search,
  Shield,
  Sparkles,
  Trash2,
  Wrench,
} from "lucide-react";
import { api } from "../lib/api";
import { useConfirm } from "../lib/confirm";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  Bootstrap,
  DigitalEmployee,
  EmployeeInput,
  EmployeePermissionLevel,
  EmployeeRuntimeMode,
  EmployeeSkill,
  ToastTone,
} from "../lib/types";
import { cn, errText } from "../lib/utils";
import {
  EmptyState,
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  textareaClass,
  Toggle,
} from "../components/ui";

const AVATAR_COLORS: Array<{ key: string; label: string; bg: string; ring: string }> = [
  { key: "indigo", label: "靛蓝", bg: "bg-indigo-600", ring: "ring-indigo-300" },
  { key: "emerald", label: "翡翠", bg: "bg-emerald-600", ring: "ring-emerald-300" },
  { key: "amber", label: "琥珀", bg: "bg-amber-500", ring: "ring-amber-300" },
  { key: "rose", label: "玫瑰", bg: "bg-rose-600", ring: "ring-rose-300" },
  { key: "sky", label: "天蓝", bg: "bg-sky-600", ring: "ring-sky-300" },
  { key: "violet", label: "紫罗兰", bg: "bg-violet-600", ring: "ring-violet-300" },
];

function avatarBg(color: string): string {
  return AVATAR_COLORS.find((item) => item.key === color)?.bg ?? "bg-indigo-600";
}

function permissionMeta(level: string): { label: string; tone: string } {
  if (level === "readonly") {
    return { label: "只读分析", tone: "bg-slate-100 text-slate-600" };
  }
  if (level === "workspace") {
    return { label: "工作区权限", tone: "bg-amber-50 text-amber-700" };
  }
  return { label: "完整本地权限", tone: "bg-emerald-50 text-emerald-700" };
}

interface EmployeeFormState {
  name: string;
  handle: string;
  role: string;
  avatarColor: string;
  bio: string;
  personaPrompt: string;
  skills: EmployeeSkill[];
  runtimeMode: EmployeeRuntimeMode;
  toolKey: string;
  defaultWorkDir: string;
  defaultVerifyCmd: string;
  permissionLevel: EmployeePermissionLevel;
  enabled: boolean;
}

function emptyForm(defaultCliTool: string): EmployeeFormState {
  return {
    name: "",
    handle: "",
    role: "",
    avatarColor: "indigo",
    bio: "",
    personaPrompt: "",
    skills: [],
    runtimeMode: "cli_agent",
    toolKey: defaultCliTool,
    defaultWorkDir: "",
    defaultVerifyCmd: "",
    permissionLevel: "full_local",
    enabled: true,
  };
}

function formFromEmployee(emp: DigitalEmployee): EmployeeFormState {
  return {
    name: emp.name,
    handle: emp.handle,
    role: emp.role,
    avatarColor: emp.avatarColor || "indigo",
    bio: emp.bio,
    personaPrompt: emp.personaPrompt,
    skills: emp.skills.map((s) => ({ ...s })),
    runtimeMode: emp.runtimeMode === "cloud_llm" ? "cloud_llm" : "cli_agent",
    toolKey: emp.toolKey ?? "",
    defaultWorkDir: emp.defaultWorkDir ?? "",
    defaultVerifyCmd: emp.defaultVerifyCmd ?? "",
    permissionLevel:
      emp.permissionLevel === "readonly" || emp.permissionLevel === "workspace"
        ? emp.permissionLevel
        : "full_local",
    enabled: emp.enabled,
  };
}

export default function EmployeesView({
  bootstrap,
  notify,
}: {
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const confirm = useConfirm();
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [loading, setLoading] = useState(true);
  const [keyword, setKeyword] = useState("");
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<DigitalEmployee | null>(null);
  const [saving, setSaving] = useState(false);

  const cliTools = useMemo(
    () => bootstrap.tools.filter((t) => t.mode === "cli"),
    [bootstrap.tools],
  );
  const defaultCliTool = cliTools[0]?.key ?? "";
  const [form, setForm] = useState<EmployeeFormState>(() => emptyForm(defaultCliTool));

  const load = useCallback(async () => {
    try {
      const list = await api.listEmployees(false);
      setEmployees(list);
    } catch (error) {
      notify(`加载数字员工失败：${errText(error)}`, "error");
    } finally {
      setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    void load();
  }, [load]);

  useTauriEvent("employees-changed", () => {
    void load();
  });

  const toolNameMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const tool of bootstrap.tools) {
      map.set(tool.key, tool.name);
    }
    return map;
  }, [bootstrap.tools]);

  const filtered = useMemo(() => {
    const kw = keyword.trim().toLowerCase();
    if (!kw) return employees;
    return employees.filter(
      (emp) =>
        emp.name.toLowerCase().includes(kw) ||
        emp.handle.toLowerCase().includes(kw) ||
        emp.role.toLowerCase().includes(kw) ||
        emp.bio.toLowerCase().includes(kw) ||
        emp.skills.some((s) => s.name.toLowerCase().includes(kw)),
    );
  }, [employees, keyword]);

  const openCreate = () => {
    setEditing(null);
    setForm(emptyForm(defaultCliTool));
    setModalOpen(true);
  };

  const openEdit = (emp: DigitalEmployee) => {
    setEditing(emp);
    setForm(formFromEmployee(emp));
    setModalOpen(true);
  };

  const handleSeedDefaults = async () => {
    try {
      const list = await api.seedDefaultEmployees(false);
      setEmployees(list);
      notify("已补齐内置数字员工预设（不会覆盖已有员工）", "success");
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleDelete = async (emp: DigitalEmployee) => {
    const ok = await confirm({
      title: "删除数字员工",
      message: `确定删除数字员工「${emp.name}（@${emp.handle}）」吗？\n已关联任务将自动解除指派，但历史群聊消息会保留。`,
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteEmployee(emp.id);
      notify(`已删除数字员工「${emp.name}」`, "success");
      void load();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const handleToggleEnabled = async (emp: DigitalEmployee) => {
    try {
      await api.updateEmployee(emp.id, {
        name: emp.name,
        handle: emp.handle,
        role: emp.role,
        avatarColor: emp.avatarColor,
        bio: emp.bio,
        personaPrompt: emp.personaPrompt,
        skills: emp.skills,
        runtimeMode: emp.runtimeMode === "cloud_llm" ? "cloud_llm" : "cli_agent",
        toolKey: emp.toolKey ?? null,
        defaultWorkDir: emp.defaultWorkDir ?? null,
        defaultVerifyCmd: emp.defaultVerifyCmd ?? null,
        permissionLevel:
          emp.permissionLevel === "readonly" || emp.permissionLevel === "workspace"
            ? emp.permissionLevel
            : "full_local",
        allowedMcpTools: emp.allowedMcpTools,
        enabled: !emp.enabled,
      });
      void load();
    } catch (error) {
      notify(errText(error), "error");
    }
  };

  const pickDefaultWorkDir = async () => {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "选择默认本地工作目录",
      });
      if (typeof picked === "string" && picked.trim()) {
        setForm((prev) => ({ ...prev, defaultWorkDir: picked }));
      }
    } catch (error) {
      notify(`选择目录失败：${errText(error)}`, "error");
    }
  };

  const addSkill = () => {
    setForm((prev) => ({
      ...prev,
      skills: [...prev.skills, { name: "", description: "", instructions: "" }],
    }));
  };

  const updateSkill = (index: number, patch: Partial<EmployeeSkill>) => {
    setForm((prev) => ({
      ...prev,
      skills: prev.skills.map((item, idx) => (idx === index ? { ...item, ...patch } : item)),
    }));
  };

  const removeSkill = (index: number) => {
    setForm((prev) => ({
      ...prev,
      skills: prev.skills.filter((_, idx) => idx !== index),
    }));
  };

  const handleSubmit = async () => {
    if (!form.name.trim()) {
      notify("请填写数字员工名称", "error");
      return;
    }
    if (!form.handle.trim()) {
      notify("请填写 @ 标识（例如 Jase、晓诗）", "error");
      return;
    }
    setSaving(true);
    try {
      const payload: EmployeeInput = {
        name: form.name.trim(),
        handle: form.handle.trim(),
        role: form.role.trim(),
        avatarColor: form.avatarColor,
        bio: form.bio.trim(),
        personaPrompt: form.personaPrompt.trim(),
        skills: form.skills.filter((s) => s.name.trim().length > 0),
        runtimeMode: form.runtimeMode,
        toolKey: form.runtimeMode === "cli_agent" ? form.toolKey || null : null,
        defaultWorkDir: form.defaultWorkDir.trim() || null,
        defaultVerifyCmd: form.defaultVerifyCmd.trim() || null,
        permissionLevel: form.permissionLevel,
        enabled: form.enabled,
      };
      if (editing) {
        await api.updateEmployee(editing.id, payload);
        notify(`已更新数字员工「${payload.name}」`, "success");
      } else {
        await api.createEmployee(payload);
        notify(`已创建数字员工「${payload.name}」`, "success");
      }
      setModalOpen(false);
      void load();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-slate-50">
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-200 bg-white px-6 py-4">
        <div>
          <h1 className="text-base font-semibold text-slate-900">数字员工管理</h1>
          <p className="mt-0.5 text-xs text-slate-500">
            自定义 AI 角色人设、技能 SOP、底层工具与本地权限；可在「聊天群组」中直接 @ 调度或在「任务工作台」指派执行
          </p>
        </div>
        <div className="flex items-center gap-2">
          <div className="relative">
            <Search
              size={14}
              className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-400"
            />
            <input
              value={keyword}
              onChange={(event) => setKeyword(event.target.value)}
              placeholder="搜索姓名、@标识、技能…"
              className="w-52 rounded-lg border border-slate-200 bg-slate-50 py-1.5 pl-8 pr-3 text-xs text-slate-700 outline-none transition focus:border-indigo-400 focus:bg-white"
            />
          </div>
          <SecondaryButton onClick={() => void handleSeedDefaults()}>
            <RotateCcw size={13} /> 补齐内置预设
          </SecondaryButton>
          <PrimaryButton onClick={openCreate}>
            <Plus size={14} /> 新建数字员工
          </PrimaryButton>
        </div>
      </header>

      <div className="flex-1 overflow-y-auto p-6">
        {loading ? (
          <div className="py-16 text-center text-xs text-slate-400">正在加载数字员工…</div>
        ) : filtered.length === 0 ? (
          <EmptyState
            icon={<Bot size={22} />}
            title={keyword ? "没有匹配的数字员工" : "还没有数字员工"}
            description="点击右上角「新建数字员工」或「补齐内置预设」快速启用 Jase、晓诗与司南资料官。"
            action={
              !keyword ? (
                <PrimaryButton onClick={() => void handleSeedDefaults()}>
                  <Sparkles size={13} /> 初始化内置预设
                </PrimaryButton>
              ) : undefined
            }
          />
        ) : (
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2 xl:grid-cols-3">
            {filtered.map((emp) => {
              const perm = permissionMeta(emp.permissionLevel);
              const engineLabel =
                emp.runtimeMode === "cloud_llm"
                  ? "云端大模型（Cloud LLM）"
                  : emp.toolKey
                    ? toolNameMap.get(emp.toolKey) ?? emp.toolKey
                    : "自动路由 CLI";
              return (
                <div
                  key={emp.id}
                  className={cn(
                    "flex flex-col rounded-2xl border border-slate-200 bg-white p-5 shadow-card transition hover:border-indigo-200",
                    !emp.enabled && "opacity-65",
                  )}
                >
                  <div className="flex items-start justify-between gap-3">
                    <div className="flex min-w-0 items-center gap-3">
                      <div
                        className={cn(
                          "flex h-11 w-11 shrink-0 items-center justify-center rounded-xl text-sm font-semibold text-white shadow-sm",
                          avatarBg(emp.avatarColor),
                        )}
                      >
                        {emp.name.slice(0, 1).toUpperCase()}
                      </div>
                      <div className="min-w-0">
                        <div className="flex items-center gap-1.5">
                          <h2 className="truncate text-sm font-semibold text-slate-900">
                            {emp.name}
                          </h2>
                          <span className="shrink-0 rounded-md bg-indigo-50 px-1.5 py-0.5 font-mono text-[11px] font-medium text-indigo-600">
                            @{emp.handle}
                          </span>
                        </div>
                        <p className="mt-0.5 truncate text-xs text-slate-500">
                          {emp.role || "通用数字助手"}
                        </p>
                      </div>
                    </div>
                    <Toggle
                      checked={emp.enabled}
                      onChange={() => void handleToggleEnabled(emp)}
                    />
                  </div>

                  {emp.bio ? (
                    <p className="mt-3 line-clamp-2 text-xs leading-5 text-slate-600">
                      {emp.bio}
                    </p>
                  ) : null}

                  <div className="mt-3 flex flex-wrap items-center gap-1.5 text-[11px]">
                    <span className="inline-flex items-center gap-1 rounded-md bg-slate-100 px-2 py-0.5 text-slate-600">
                      <Wrench size={11} /> {engineLabel}
                    </span>
                    <span
                      className={cn(
                        "inline-flex items-center gap-1 rounded-md px-2 py-0.5 font-medium",
                        perm.tone,
                      )}
                    >
                      <Shield size={11} /> {perm.label}
                    </span>
                  </div>

                  {emp.skills.length > 0 ? (
                    <div className="mt-3 flex flex-wrap gap-1.5">
                      {emp.skills.map((skill, idx) => (
                        <span
                          key={`${skill.name}-${idx}`}
                          title={skill.description || skill.instructions}
                          className="rounded-full border border-slate-200 bg-slate-50 px-2.5 py-0.5 text-[11px] text-slate-600"
                        >
                          {skill.name}
                        </span>
                      ))}
                    </div>
                  ) : null}

                  <div className="mt-4 flex items-center justify-between border-t border-slate-100 pt-3">
                    <span
                      className="max-w-[180px] truncate text-[11px] text-slate-400"
                      title={emp.defaultWorkDir ?? ""}
                    >
                      {emp.defaultWorkDir ? `目录：${emp.defaultWorkDir}` : "未绑定默认目录"}
                    </span>
                    <div className="flex items-center gap-1">
                      <button
                        type="button"
                        onClick={() => openEdit(emp)}
                        className="inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-xs text-slate-600 transition hover:bg-slate-100 hover:text-indigo-600"
                      >
                        <Pencil size={12} /> 编辑
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleDelete(emp)}
                        className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-xs text-slate-400 transition hover:bg-rose-50 hover:text-rose-600"
                      >
                        <Trash2 size={12} />
                      </button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <Modal
        open={modalOpen}
        onClose={() => setModalOpen(false)}
        title={editing ? `编辑数字员工 · ${editing.name}` : "新建数字员工"}
        description="人设提示词与技能 SOP 会在群聊 @ 调度或任务派发时自动注入执行上下文"
        width="max-w-3xl"
        footer={
          <>
            <SecondaryButton onClick={() => setModalOpen(false)}>取消</SecondaryButton>
            <PrimaryButton onClick={() => void handleSubmit()} disabled={saving}>
              {saving ? "保存中…" : editing ? "保存修改" : "创建员工"}
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-4">
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
            <Field label="员工名称">
              <input
                value={form.name}
                onChange={(e) => setForm((p) => ({ ...p, name: e.target.value }))}
                placeholder="例如：Jase / 晓诗"
                className={inputClass}
              />
            </Field>
            <Field label="@ 标识（唯一）" hint="群聊中通过 @此标识 触发">
              <input
                value={form.handle}
                onChange={(e) => setForm((p) => ({ ...p, handle: e.target.value }))}
                placeholder="例如：Jase"
                className={inputClass}
              />
            </Field>
            <Field label="角色定位">
              <input
                value={form.role}
                onChange={(e) => setForm((p) => ({ ...p, role: e.target.value }))}
                placeholder="例如：AI 开发工程师"
                className={inputClass}
              />
            </Field>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2">
              <span className="text-xs font-medium text-slate-600">头像色系</span>
              <div className="flex items-center gap-1.5">
                {AVATAR_COLORS.map((c) => (
                  <button
                    key={c.key}
                    type="button"
                    title={c.label}
                    onClick={() => setForm((p) => ({ ...p, avatarColor: c.key }))}
                    className={cn(
                      "h-6 w-6 rounded-full transition",
                      c.bg,
                      form.avatarColor === c.key ? `ring-2 ring-offset-2 ${c.ring}` : "opacity-65 hover:opacity-100",
                    )}
                  />
                ))}
              </div>
            </div>
            <Toggle
              checked={form.enabled}
              onChange={(v) => setForm((p) => ({ ...p, enabled: v }))}
              label="启用该数字员工"
            />
          </div>

          <Field label="简介（可选）">
            <input
              value={form.bio}
              onChange={(e) => setForm((p) => ({ ...p, bio: e.target.value }))}
              placeholder="一句话说明擅长的工作方向…"
              className={inputClass}
            />
          </Field>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
            <Field label="执行引擎">
              <select
                value={form.runtimeMode}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    runtimeMode: e.target.value as EmployeeRuntimeMode,
                  }))
                }
                className={inputClass}
              >
                <option value="cli_agent">本地 CLI 超级助手（推荐）</option>
                <option value="cloud_llm">云端大模型轻量对话</option>
              </select>
            </Field>
            <Field label="绑定 CLI 工具">
              <select
                value={form.toolKey}
                disabled={form.runtimeMode !== "cli_agent"}
                onChange={(e) => setForm((p) => ({ ...p, toolKey: e.target.value }))}
                className={cn(inputClass, form.runtimeMode !== "cli_agent" && "bg-slate-50 opacity-60")}
              >
                <option value="">自动路由可用 CLI</option>
                {cliTools.map((t) => (
                  <option key={t.key} value={t.key}>
                    {t.name}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="权限级别">
              <select
                value={form.permissionLevel}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    permissionLevel: e.target.value as EmployeePermissionLevel,
                  }))
                }
                className={inputClass}
              >
                <option value="full_local">完整本地权限（可读写目录与运行命令）</option>
                <option value="workspace">工作区权限（仅操作 WorkSinan 数据）</option>
                <option value="readonly">只读分析（仅检索与审查）</option>
              </select>
            </Field>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field label="默认工作目录（可选）">
              <div className="flex gap-2">
                <input
                  value={form.defaultWorkDir}
                  onChange={(e) => setForm((p) => ({ ...p, defaultWorkDir: e.target.value }))}
                  placeholder="/path/to/project"
                  className={inputClass}
                />
                <SecondaryButton onClick={() => void pickDefaultWorkDir()} className="shrink-0">
                  <FolderOpen size={13} /> 选择
                </SecondaryButton>
              </div>
            </Field>
            <Field label="默认验收命令（可选）">
              <input
                value={form.defaultVerifyCmd}
                onChange={(e) => setForm((p) => ({ ...p, defaultVerifyCmd: e.target.value }))}
                placeholder="例如：cargo test 或 npm run build"
                className={inputClass}
              />
            </Field>
          </div>

          <Field label="人设 System Prompt" hint="定义角色背景、工作原则与汇报风格">
            <textarea
              value={form.personaPrompt}
              onChange={(e) => setForm((p) => ({ ...p, personaPrompt: e.target.value }))}
              rows={4}
              placeholder="例如：你是 Jase，资深全栈 AI 开发工程师…"
              className={textareaClass}
            />
          </Field>

          <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-4">
            <div className="mb-3 flex items-center justify-between">
              <div>
                <p className="text-xs font-semibold text-slate-800">技能与执行 SOP</p>
                <p className="text-[11px] text-slate-500">
                  为数字员工配置专项技能与执行规范，派发任务与群聊调用时自动生效
                </p>
              </div>
              <SecondaryButton onClick={addSkill} className="px-2.5 py-1">
                <Plus size={12} /> 添加技能
              </SecondaryButton>
            </div>
            {form.skills.length === 0 ? (
              <p className="py-3 text-center text-xs text-slate-400">
                暂未配置技能，点击右上角「添加技能」补充
              </p>
            ) : (
              <div className="space-y-3">
                {form.skills.map((skill, idx) => (
                  <div
                    key={idx}
                    className="rounded-xl border border-slate-200 bg-white p-3"
                  >
                    <div className="mb-2 flex items-center gap-2">
                      <input
                        value={skill.name}
                        onChange={(e) => updateSkill(idx, { name: e.target.value })}
                        placeholder="技能名称（如：代码 Diff 审查）"
                        className={cn(inputClass, "py-1.5 text-xs font-medium")}
                      />
                      <button
                        type="button"
                        onClick={() => removeSkill(idx)}
                        className="rounded-lg p-1.5 text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                        title="删除技能"
                      >
                        <Trash2 size={13} />
                      </button>
                    </div>
                    <input
                      value={skill.description}
                      onChange={(e) => updateSkill(idx, { description: e.target.value })}
                      placeholder="技能简介（可选）"
                      className={cn(inputClass, "mb-2 py-1.5 text-xs")}
                    />
                    <textarea
                      value={skill.instructions}
                      onChange={(e) => updateSkill(idx, { instructions: e.target.value })}
                      placeholder="执行 SOP 与约束（例如：先调用 MCP get_task_result 获取变更摘要，再跑 git diff 与测试）"
                      rows={2}
                      className={cn(textareaClass, "py-1.5 text-xs")}
                    />
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </Modal>
    </div>
  );
}
