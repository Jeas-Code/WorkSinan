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
import { TeamReportModal } from "./workbench/TeamReportModal";
import { workload,reviewerHint } from "./workbench/planning";
import { stateLabel, type Open, type WorkspaceData } from "./workbench/model";
import {
  describeEmployee, emptyProfile, families, familyKeys, matchesEmployee, mergeSkills, sameSkillPeers,
} from "../lib/employeeDirectory";
import { roleTemplates } from "../lib/employeeTemplates";
import { useConfirm } from "../lib/confirm";
import { useTauriEvent } from "../lib/useTauriEvent";
import type {
  Bootstrap,
  DigitalEmployee,
  EmployeeInput,
  EmployeeProfile,
  JobFamily,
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
  profile: EmployeeProfile;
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
    permissionLevel: "workspace",
    profile: { ...emptyProfile },
    enabled: true,
  };
}

function formFromEmployee(emp: DigitalEmployee): EmployeeFormState {
  return {
    name: emp.name,
    handle: emp.handle,
    role: emp.role,
    profile: { ...emptyProfile, ...emp.profile },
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
  workspace,
  initialEmployee,
  onOpen,
}: {
  workspace?: WorkspaceData;
  initialEmployee?: string;
  onOpen?: Open;
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const confirm = useConfirm();
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [loading, setLoading] = useState(true);
  const [keyword, setKeyword] = useState("");
  const [focused,setFocused]=useState(initialEmployee);
  const [project,setProject]=useState("");
  const [inspecting,setInspecting]=useState("");
  const [reportEmployee,setReportEmployee]=useState<string|null>(null);
  const [probe,setProbe]=useState<Record<string,string>>({});
  const [checking,setChecking]=useState(false);
  const loads=useMemo(()=>workload(workspace?.overview.items??[],project),[workspace,project]);
  const checkTools=async()=>{
    setChecking(true);
    try {
      const [results,cloud]=await Promise.all([api.probeTools(),api.getCloudLlmConfig()]);
      const next:Record<string,string>={};
      for(const r of results)next[r.key]=r.found?"已检测到本地工具":"未检测到工具";
      next.cloud_llm=cloud.configured?"云端模型已配置":"云端模型未配置";
      setProbe(next);
    }catch(error){notify(errText(error),"error");}
    finally{setChecking(false);}
  };
  const [family, setFamily] = useState<JobFamily | "">("");
  const [department, setDepartment] = useState("");
  const [status, setStatus] = useState("");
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

  const directory = useMemo(() => employees.map(emp => ({ emp, ...describeEmployee(emp) })), [employees]);
  const peers = useMemo(() => sameSkillPeers(employees), [employees]);
  const departments = [...new Set(directory.map(item => item.department).filter(Boolean))].sort();
  const inScope = workspace?.overview.items.filter(t=>t.blocked!=="cancelled" && (!project||t.projectId===project));
  const records=inScope?.filter(t=>t.employeeId===inspecting)??[];
  const candidates = directory.filter(item =>
    (!focused || item.emp.id===focused) &&
    (!project || loads.has(item.emp.id)) &&
    (!department || item.department === department) &&
    (!status || (status === "pending" && item.pending) || (status === "similar" && peers.has(item.emp.id)) ||
      item.emp.permissionLevel === status) &&
    matchesEmployee(item.emp, keyword));
  const filtered = family ? candidates.filter(item => item.family === family) : candidates;
  const draft = describeEmployee({ ...form, profile: undefined });
  const patchProfile = (patch: Partial<EmployeeProfile>) =>
    setForm(prev => ({ ...prev, profile: { ...prev.profile, ...patch } }));

  const applyTemplate = (index: number) => {
    const template = roleTemplates[index];
    if (!template) return;
    const skills = mergeSkills(form.skills, template.skills);
    if (skills.length > 20) {
      notify("应用后将超过 20 项技能，请先精简已有技能。", "error");
      return;
    }
    setForm(prev => ({
      ...prev,
      role: prev.role || template.role,
      skills,
      profile: {
        ...prev.profile,
        family: prev.profile.family ?? (prev.role ? null : template.family),
        deliverables: prev.profile.deliverables || template.deliverables,
        boundaries: prev.profile.boundaries || template.boundaries,
      },
    }));
  };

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
        profile: {
          ...form.profile,
          department: form.profile.department.trim(),
          tags: form.profile.tags.trim(),
          deliverables: form.profile.deliverables.trim(),
          boundaries: form.profile.boundaries.trim(),
        },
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
            {filtered.length} / {employees.length} 位员工 · {directory.filter(item => item.pending).length} 位分工待确认
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative">
            <Search
              size={14}
              className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-400"
            />
            <input
              value={keyword}
              onChange={(event) => setKeyword(event.target.value)}
              placeholder="搜索岗位、姓名、技能、交付物…"
              aria-label="搜索数字员工"
              className="w-52 rounded-lg border border-slate-200 bg-slate-50 py-1.5 pl-8 pr-3 text-xs text-slate-700 outline-none transition focus:border-indigo-400 focus:bg-white"
            />
          </div>
          <select aria-label="部门" value={department} onChange={e => setDepartment(e.target.value)}
            className="max-w-36 rounded-lg border border-slate-200 bg-white p-2 text-xs">
            <option value="">所有部门</option>
            {departments.map(org => <option key={org}>{org}</option>)}
          </select>
          <select aria-label="分工或权限" value={status} onChange={e => setStatus(e.target.value)}
            className="rounded-lg border border-slate-200 bg-white p-2 text-xs">
            <option value="">全部状态</option>
            <option value="pending">分工待确认</option>
            <option value="similar">技能名称相同</option>
            <option value="full_local">完整本地权限</option>
            <option value="workspace">工作区权限</option>
            <option value="readonly">只读分析</option>
          </select>
          <SecondaryButton onClick={() => void handleSeedDefaults()}>
            <RotateCcw size={13} /> 补齐内置预设
          </SecondaryButton>
          <PrimaryButton onClick={openCreate}>
            <Plus size={14} /> 新建数字员工
          </PrimaryButton>
        </div>
      </header>

      <div className="flex-1 overflow-y-auto p-6">
        <div className="mb-4 flex flex-wrap items-center gap-3 text-xs">
          <label>当前工作负荷
            <select className="ml-2 max-w-52 rounded-lg border border-slate-200 bg-white p-2" value={project} onChange={e=>setProject(e.target.value)}>
              <option value="">全部项目</option>
              {workspace?.projects.map(p=><option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </label>
          <SecondaryButton onClick={()=>setReportEmployee(focused??"")}>历史工作汇报</SecondaryButton>
          <SecondaryButton onClick={()=>void checkTools()} disabled={checking}>{checking?"检测中…":"检测工具配置"}</SecondaryButton>
          {focused&&<SecondaryButton onClick={()=>setFocused(undefined)}>查看全员</SecondaryButton>}
          <span className="text-slate-500">按当前主责任务统计 · 未明确归属员工 {inScope?.filter(t=>!t.employeeId||!employees.some(e=>e.id===t.employeeId)).length??"—"} 项</span>
        </div>
        <div className="mb-4 flex flex-wrap gap-2" role="group" aria-label="主能力分类">
          {(["", ...familyKeys] as const).map(key => (
            <button type="button" key={key} aria-pressed={key === family} onClick={() => setFamily(key)}
              className={cn("rounded-full border px-3 py-1.5 text-xs font-medium",
                key === family ? "border-indigo-600 bg-indigo-600 text-white" : "border-slate-200 bg-white text-slate-600 hover:border-indigo-300")}>
              {key ? families[key] : "全部能力"} · {key ? candidates.filter(item => item.family === key).length : candidates.length}
            </button>
          ))}
        </div>
        {loading ? (
          <div className="py-16 text-center text-xs text-slate-400">正在加载数字员工…</div>
        ) : filtered.length === 0 ? (
          <EmptyState
            icon={<Bot size={22} />}
            title={employees.length ? "没有匹配的数字员工" : "还没有数字员工"}
            description={employees.length ? "试试其他岗位、部门或技能关键词。" : "新建数字员工，或启用 Jase、晓诗与司南资料官。"}
            action={
              !employees.length ? (
                <PrimaryButton onClick={() => void handleSeedDefaults()}>
                  <Sparkles size={13} /> 初始化内置预设
                </PrimaryButton>
              ) : <SecondaryButton onClick={() => {
                setKeyword(""); setDepartment(""); setFamily(""); setStatus("");setFocused(undefined);setProject("");
              }}>清除筛选</SecondaryButton>
            }
          />
        ) : (
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2 xl:grid-cols-3">
            {filtered.map(({ emp, family: group, department: org, pending, position, example }) => {
              const perm = permissionMeta(emp.permissionLevel);
              const load=loads.get(emp.id);
              const checked=probe[emp.runtimeMode==="cloud_llm"?"cloud_llm":emp.toolKey??""];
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
                          <h2 title={position} className="truncate text-sm font-semibold text-slate-900">
                            {position}
                          </h2>
                          <span className="shrink-0 rounded-md bg-indigo-50 px-1.5 py-0.5 font-mono text-[11px] font-medium text-indigo-600">
                            @{emp.handle}
                          </span>
                        </div>
                        <p className="mt-0.5 truncate text-xs text-slate-500">
                          {[emp.name, org].filter(Boolean).join(" · ")}
                        </p>
                      </div>
                    </div>
                    <Toggle
                      checked={emp.enabled}
                      onChange={() => void handleToggleEnabled(emp)}
                    />
                  </div>

                  <div className="mt-3 flex flex-wrap gap-2 text-[11px]">
                    <span className="font-medium text-indigo-600">{families[group]}</span>
                    {!emp.profile?.family && group !== "other" && <span className="text-slate-400">自动归类</span>}
                    {pending && <span className="font-medium text-amber-700">分工待确认</span>}
                    {!emp.enabled && <span className="text-slate-500">已停用</span>}
                    {emp.profile?.tags && <span className="break-all text-slate-500">{emp.profile.tags}</span>}
                  </div>
                  {emp.bio ? (
                    <p className="mt-3 line-clamp-2 text-xs leading-5 text-slate-600">
                      {emp.bio}
                    </p>
                  ) : null}

                  {(emp.profile?.deliverables || example) && (
                    <p className="mt-2 break-words text-xs text-slate-700">
                      <strong className="mr-2">{example ? "交付示例" : "交付物"}</strong>
                      {example || emp.profile?.deliverables}
                    </p>
                  )}
                  {emp.profile?.boundaries && (
                    <p className="mt-2 break-words text-xs text-slate-500">
                      <strong className="mr-2">边界</strong>{emp.profile.boundaries}
                    </p>
                  )}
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

                  <p className="mt-2 break-words text-xs leading-5 text-slate-500">{reviewerHint(emp)}
                    {checked&&<span className="ml-2 font-medium text-indigo-600">{checked}</span>}
                  </p>
                  {workspace&&<button type="button" className="mt-3 grid w-full grid-cols-5 gap-1 rounded-lg bg-slate-50 p-2 text-center text-xs hover:bg-indigo-50"
                    onClick={()=>setInspecting(emp.id)} aria-label={"查看"+emp.name+"的工作负荷"}>
                    {([["待办",load?.todo],["执行",load?.running],["待确认",load?.waiting],["失败",load?.failed],["完成",load?.done]] as const).map(([label,value])=>
                      <span key={label} className="min-w-0"><b className="block truncate tabular-nums text-slate-800" title={String(value??0)}>{value??0}</b>
                        <span className="block truncate text-[11px] text-slate-500">{label}</span>
                      </span>)}
                  </button>}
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

                  {peers.has(emp.id) && (
                    <p className="mt-2 text-[11px] text-slate-500">
                      与 {peers.get(emp.id)?.join("、")} 的技能名称相同，具体 SOP 可能不同。
                    </p>
                  )}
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

      {reportEmployee!==null&&<TeamReportModal
        employees={employees}
        projects={workspace?.projects??[]}
        initialProject={project}
        initialEmployee={reportEmployee}
        close={()=>setReportEmployee(null)}
        openTask={id=>onOpen?.("tasks",id)}
      />}
      <Modal open={!!inspecting} title={(employees.find(e=>e.id===inspecting)?.name??"员工")+" · 工作负荷"}
        description={"当前范围内共 "+records.length+" 项主责任务。完成数按任务统计，重复执行不会重复计数。"} onClose={()=>setInspecting("")}>
        {records.slice(0,100).map(t=><button key={t.id} type="button" onClick={()=>onOpen?.("tasks",t.id)}
          className="flex w-full justify-between gap-2 border-b border-slate-200 py-2 text-left text-sm hover:text-indigo-600">
          <span className="truncate">{t.title}</span><span className="shrink-0 text-xs">{stateLabel(t)}</span>
        </button>)}
        {records.length>100&&<p className="mt-2 text-xs">显示最近 100 项。请在任务看板按员工查询完整记录。</p>}
        <div className="mt-4 flex gap-2">
          <SecondaryButton onClick={()=>{setReportEmployee(inspecting);setInspecting("");}}>该员工历史汇报</SecondaryButton>
          <SecondaryButton onClick={()=>onOpen?.("board")}>任务看板</SecondaryButton>
          <SecondaryButton onClick={()=>onOpen?.("monitor")}>工具与额度</SecondaryButton>
        </div>
      </Modal>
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
          <Field label="复用岗位模板" hint="只补充空白岗位、交付要求和缺失技能，保存后独立维护">
            <select className={inputClass} value="" onChange={e => applyTemplate(Number(e.target.value))}>
              <option value="" disabled>选择模板，保留已有同名 SOP</option>
              {roleTemplates.map((t, i) => <option key={t.role} value={i}>{t.role}</option>)}
            </select>
          </Field>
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

          <div className="grid gap-3 sm:grid-cols-3">
            <Field label="主能力">
              <select className={inputClass} value={form.profile.family ?? ""}
                onChange={e => patchProfile({ family: (e.target.value as JobFamily) || null })}>
                <option value="">自动 · {families[draft.family]}</option>
                {familyKeys.map(key => <option key={key} value={key}>{families[key]}</option>)}
              </select>
            </Field>
            <Field label="部门">
              <input className={inputClass} value={form.profile.department}
                placeholder={draft.department || "例如 咨询部"} onChange={e => patchProfile({ department: e.target.value })} />
            </Field>
            <Field label="分工状态">
              <select className={inputClass} value={String(form.profile.pending ?? "")}
                onChange={e => patchProfile({ pending: e.target.value ? e.target.value === "true" : null })}>
                <option value="">自动{draft.pending ? " · 待确认" : ""}</option>
                <option value="true">待确认</option>
                <option value="false">已确认</option>
              </select>
            </Field>
          </div>
          <Field label="专业与地区标签" hint="用于搜索和推荐">
            <input className={inputClass} value={form.profile.tags} placeholder="例如 香港、越南、跨境架构"
              onChange={e => patchProfile({ tags: e.target.value })} />
          </Field>
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="预期交付物" hint="写入执行上下文">
              <textarea className={textareaClass} rows={2} value={form.profile.deliverables}
                placeholder="例如 架构对比表、依据及材料清单" onChange={e => patchProfile({ deliverables: e.target.value })} />
            </Field>
            <Field label="职责边界与人工复核" hint="写入执行上下文">
              <textarea className={textareaClass} rows={2} value={form.profile.boundaries}
                placeholder="例如 仅拟草稿，对外发布前由负责人复核" onChange={e => patchProfile({ boundaries: e.target.value })} />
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

          <div className="break-words rounded-lg bg-slate-50 p-3 text-xs leading-5 text-slate-600">
            MCP 白名单 · {editing?.allowedMcpTools.length && !editing.allowedMcpTools.includes("*")
              ? editing.allowedMcpTools.join("、") : "使用权限级别允许的全部工具"}
            <p>岗位模板不会改变授权。CLI 的实际读写范围还取决于本机工具配置。</p>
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
