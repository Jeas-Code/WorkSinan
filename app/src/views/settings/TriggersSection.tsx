import { useCallback, useEffect, useState } from "react";
import { Bot, Clock, GitBranch, Loader2, Play, Plus, Trash2 } from "lucide-react";
import { api } from "../../lib/api";
import { useTauriEvent } from "../../lib/useTauriEvent";
import { useConfirm } from "../../lib/confirm";
import type {
  Bootstrap,
  DigitalEmployee,
  DocumentItem,
  PlaybookItem,
  ToastTone,
  TriggerInput,
  TriggerItem,
} from "../../lib/types";
import { errText } from "../../lib/utils";
import {
  Field,
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
  SectionCard,
  textareaClass,
  Toggle,
} from "../../components/ui";

export function TriggersSection({
  bootstrap,
  notify,
}: {
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const confirm = useConfirm();
  const [triggers, setTriggers] = useState<TriggerItem[]>([]);
  const [documents, setDocuments] = useState<DocumentItem[]>([]);
  const [playbooks, setPlaybooks] = useState<PlaybookItem[]>([]);
  const [employees, setEmployees] = useState<DigitalEmployee[]>([]);
  const [loading, setLoading] = useState(true);
  const [showModal, setShowModal] = useState(false);
  const [busyId, setBusyId] = useState("");

  const [name, setName] = useState("");
  const [scheduleKind, setScheduleKind] = useState<"daily" | "weekly" | "interval">("daily");
  const [scheduleValue, setScheduleValue] = useState("09:00");
  const [playbookId, setPlaybookId] = useState("");
  const [employeeId, setEmployeeId] = useState("");
  const [taskTitle, setTaskTitle] = useState("");
  const [taskDescription, setTaskDescription] = useState("");
  const [assignedTool, setAssignedTool] = useState("");
  const [workDir, setWorkDir] = useState("");
  const [verifyCmd, setVerifyCmd] = useState("");
  const [selectedDocs, setSelectedDocs] = useState<string[]>([]);
  const [autoRun, setAutoRun] = useState(true);
  const [autoApprove, setAutoApprove] = useState(false);
  const [saving, setSaving] = useState(false);

  const loadTriggers = useCallback(async () => {
    try {
      setTriggers(await api.listTriggers());
    } catch (error) {
      notify(`加载定时触发器失败：${errText(error)}`, "error");
    } finally {
      setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    void loadTriggers();
    api
      .listDocuments()
      .then(setDocuments)
      .catch(() => setDocuments([]));
    api
      .listPlaybooks()
      .then(setPlaybooks)
      .catch(() => setPlaybooks([]));
    api
      .listEmployees(true)
      .then(setEmployees)
      .catch(() => setEmployees([]));
  }, [loadTriggers]);

  useTauriEvent("triggers-changed", () => void loadTriggers());

  const resetForm = () => {
    setName("");
    setScheduleKind("daily");
    setScheduleValue("09:00");
    setPlaybookId("");
    setEmployeeId("");
    setTaskTitle("");
    setTaskDescription("");
    setAssignedTool("");
    setWorkDir("");
    setVerifyCmd("");
    setSelectedDocs([]);
    setAutoRun(true);
    setAutoApprove(false);
  };

  const handleCreate = async () => {
    if (!name.trim() || !taskTitle.trim()) {
      notify("请填写触发器名称和生成的任务标题", "error");
      return;
    }
    setSaving(true);
    try {
      const input: TriggerInput = {
        name: name.trim(),
        enabled: true,
        scheduleKind,
        scheduleValue: scheduleValue.trim(),
        taskTitle: taskTitle.trim(),
        taskDescription: taskDescription.trim(),
        assignedTool: assignedTool || null,
        workDir: workDir.trim() || null,
        verifyCmd: verifyCmd.trim() || null,
        autoRun,
        autoApprove,
        maxRetries: 1,
        priority: 0,
        tags: ["定时任务"],
        contextDocIds: selectedDocs,
        playbookId: playbookId || null,
        employeeId: !playbookId && employeeId ? employeeId : null,
      };
      await api.createTrigger(input);
      notify("定时触发器已创建", "success");
      setShowModal(false);
      resetForm();
      await loadTriggers();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSaving(false);
    }
  };

  const toggleEnabled = async (item: TriggerItem, next: boolean) => {
    setBusyId(item.id);
    try {
      const kind: "daily" | "weekly" | "interval" =
        item.scheduleKind === "interval"
          ? "interval"
          : item.scheduleKind === "weekly"
            ? "weekly"
            : "daily";
      await api.updateTrigger(item.id, {
        name: item.name,
        enabled: next,
        scheduleKind: kind,
        scheduleValue: item.scheduleValue,
        taskTitle: item.taskTitle,
        taskDescription: item.taskDescription,
        assignedTool: item.assignedTool,
        workDir: item.workDir,
        verifyCmd: item.verifyCmd,
        autoRun: item.autoRun,
        autoApprove: item.autoApprove,
        maxRetries: item.maxRetries,
        priority: item.priority,
        tags: item.tags,
        contextDocIds: item.contextDocIds ?? [],
        playbookId: item.playbookId ?? null,
        employeeId: item.employeeId ?? null,
      });
      await loadTriggers();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyId("");
    }
  };

  const handleRunNow = async (item: TriggerItem) => {
    setBusyId(item.id);
    try {
      const task = await api.runTriggerNow(item.id);
      notify(`已生成待办「${task.title}」`, "success");
      await loadTriggers();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyId("");
    }
  };

  const handleDelete = async (item: TriggerItem) => {
    if (
      !(await confirm({
        title: "删除定时触发器",
        message: `确定删除定时触发器「${item.name}」吗？`,
        danger: true,
      }))
    ) {
      return;
    }
    setBusyId(item.id);
    try {
      await api.deleteTrigger(item.id);
      notify("定时触发器已删除", "success");
      await loadTriggers();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setBusyId("");
    }
  };

  return (
    <>
      <SectionCard
        title="定时触发器（周期自动建单）"
        description="按每日、每周/工作日或间隔分钟数自动生成待办（可指派数字员工或拉起 Playbook 流水线），标题与描述支持 {date} 占位符"
        actions={
          <PrimaryButton
            onClick={() => {
              resetForm();
              setShowModal(true);
            }}
          >
            <Plus size={13} /> 新建触发器
          </PrimaryButton>
        }
      >
        {loading ? (
          <div className="flex justify-center py-6 text-slate-400">
            <Loader2 size={16} className="animate-spin" />
          </div>
        ) : triggers.length === 0 ? (
          <p className="rounded-xl border border-dashed border-slate-200 px-4 py-6 text-center text-xs text-slate-400">
            暂无定时触发器。可配置如「每天 18:30 汇总 Git 提交并生成日报」或「每 120 分钟巡检代码库」。
          </p>
        ) : (
          <div className="space-y-2">
            {triggers.map((item) => (
              <div
                key={item.id}
                className="flex items-center justify-between gap-3 rounded-xl border border-slate-200 px-4 py-3"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <Clock size={13} className="shrink-0 text-indigo-500" />
                    <span className="text-xs font-medium text-slate-800">
                      {item.name}
                    </span>
                    <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-600">
                      {item.scheduleKind === "daily"
                        ? `每日 ${item.scheduleValue}`
                        : item.scheduleKind === "weekly"
                          ? `每周 ${item.scheduleValue}`
                          : `每 ${item.scheduleValue} 分钟`}
                    </span>
                    {item.playbookId ? (
                      <span className="inline-flex items-center gap-1 rounded bg-violet-50 px-1.5 py-0.5 text-[10px] text-violet-700">
                        <GitBranch size={10} />
                        流水线：{playbooks.find((p) => p.id === item.playbookId)?.name ?? item.playbookId}
                      </span>
                    ) : item.employeeId ? (
                      <span className="inline-flex items-center gap-1 rounded bg-sky-50 px-1.5 py-0.5 text-[10px] text-sky-700">
                        <Bot size={10} />
                        @{employees.find((e) => e.id === item.employeeId)?.handle ?? item.employeeId}
                      </span>
                    ) : null}
                    {item.autoRun ? (
                      <span className="rounded bg-teal-50 px-1.5 py-0.5 text-[10px] text-teal-700">
                        自动执行
                      </span>
                    ) : null}
                    {(item.contextDocIds?.length ?? 0) > 0 ? (
                      <span className="rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] text-indigo-700">
                        关联文档 {item.contextDocIds?.length}
                      </span>
                    ) : null}
                  </div>
                  <p className="mt-1 truncate text-[11px] text-slate-500">
                    任务模板：{item.taskTitle}
                  </p>
                  <p className="mt-0.5 text-[10.5px] text-slate-400">
                    下次触发：{item.nextRunAt ?? "未计算"} · 上次触发：
                    {item.lastRunAt ?? "从未"}
                  </p>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <Toggle
                    checked={item.enabled}
                    onChange={(next) => void toggleEnabled(item, next)}
                    label={item.enabled ? "启用" : "停用"}
                  />
                  <SecondaryButton
                    onClick={() => void handleRunNow(item)}
                    disabled={busyId === item.id}
                    className="px-2 py-1"
                  >
                    <Play size={12} /> 立即试跑
                  </SecondaryButton>
                  <SecondaryButton
                    onClick={() => void handleDelete(item)}
                    disabled={busyId === item.id}
                    className="px-2 py-1 text-rose-600 hover:bg-rose-50"
                  >
                    <Trash2 size={12} />
                  </SecondaryButton>
                </div>
              </div>
            ))}
          </div>
        )}
      </SectionCard>

      <Modal
        open={showModal}
        onClose={() => setShowModal(false)}
        title="新建定时触发器"
        description="到期后由主动巡检自动创建待办任务；任务标题与描述中的 {date} 会自动替换为当天日期"
        width="max-w-xl"
        footer={
          <>
            <SecondaryButton onClick={() => setShowModal(false)}>取消</SecondaryButton>
            <PrimaryButton onClick={() => void handleCreate()} disabled={saving}>
              {saving ? <Loader2 size={13} className="animate-spin" /> : null}
              保存触发器
            </PrimaryButton>
          </>
        }
      >
        <div className="space-y-3">
          <Field label="触发器名称">
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如：每日开发进度日报"
              className={inputClass}
            />
          </Field>
          <div className="grid grid-cols-2 gap-3">
            <Field label="周期类型">
              <select
                value={scheduleKind}
                onChange={(e) => {
                  const val = e.target.value;
                  const next: "daily" | "weekly" | "interval" =
                    val === "interval" ? "interval" : val === "weekly" ? "weekly" : "daily";
                  setScheduleKind(next);
                  setScheduleValue(
                    next === "daily" ? "09:00" : next === "weekly" ? "workdays 09:00" : "60",
                  );
                }}
                className={inputClass}
              >
                <option value="daily">每日固定时间（HH:MM）</option>
                <option value="weekly">每周指定星期（如 workdays 09:00 或 1,3,5 18:00）</option>
                <option value="interval">固定间隔（分钟）</option>
              </select>
            </Field>
            <Field
              label={
                scheduleKind === "daily"
                  ? "触发时刻（HH:MM）"
                  : scheduleKind === "weekly"
                    ? "星期与时刻（1-7 / workdays / weekends）"
                    : "间隔分钟数（最小 5）"
              }
            >
              <input
                value={scheduleValue}
                onChange={(e) => setScheduleValue(e.target.value)}
                placeholder={
                  scheduleKind === "daily"
                    ? "18:30"
                    : scheduleKind === "weekly"
                      ? "workdays 09:00 或 1,3,5 18:00"
                      : "120"
                }
                className={inputClass}
              />
            </Field>
          </div>
          <Field label="触发执行模式（可选绑定 Playbook 流水线）">
            <select
              value={playbookId}
              onChange={(e) => setPlaybookId(e.target.value)}
              className={inputClass}
            >
              <option value="">生成单个待办任务（默认）</option>
              {playbooks.map((pb) => (
                <option key={pb.id} value={pb.id}>
                  拉起流水线：{pb.name}（{pb.steps.length} 步）
                </option>
              ))}
            </select>
          </Field>
          {!playbookId && employees.length > 0 ? (
            <Field label="指派数字员工（可选，将继承其人设、工具与默认目录）">
              <select
                value={employeeId}
                onChange={(e) => setEmployeeId(e.target.value)}
                className={inputClass}
              >
                <option value="">不指派数字员工</option>
                {employees.map((emp) => (
                  <option key={emp.id} value={emp.id}>
                    {emp.name}（@{emp.handle} · {emp.role || "数字员工"}）
                  </option>
                ))}
              </select>
            </Field>
          ) : null}
          <Field label={playbookId ? "流水线主题 / 目标（支持 {date}）" : "生成的任务标题"}>
            <input
              value={taskTitle}
              onChange={(e) => setTaskTitle(e.target.value)}
              placeholder={
                playbookId
                  ? "例如：{date} 项目进展与代码巡检"
                  : "例如：汇总 {date} Git 提交与会议待办并输出日报"
              }
              className={inputClass}
            />
          </Field>
          {!playbookId ? (
            <Field label="任务描述（可选）">
              <textarea
                value={taskDescription}
                onChange={(e) => setTaskDescription(e.target.value)}
                rows={3}
                placeholder="描述 AI 需要执行的检查项与交付产物格式…"
                className={textareaClass}
              />
            </Field>
          ) : null}
          <div className="grid grid-cols-2 gap-3">
            <Field label="指定 CLI 工具（留空则自动路由）">
              <select
                value={assignedTool}
                onChange={(e) => setAssignedTool(e.target.value)}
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
            <Field label="自动验收命令（可选）">
              <input
                value={verifyCmd}
                onChange={(e) => setVerifyCmd(e.target.value)}
                placeholder="如 npm test / cargo test"
                className={inputClass}
              />
            </Field>
          </div>
          <Field label="本地工作目录（可选）">
            <input
              value={workDir}
              onChange={(e) => setWorkDir(e.target.value)}
              placeholder="/Users/..."
              className={inputClass}
            />
          </Field>
          {documents.length > 0 ? (
            <Field label={`关联知识库 / 会议文档（可选，已选 ${selectedDocs.length} 篇）`}>
              <div className="max-h-32 space-y-1 overflow-y-auto rounded-lg border border-slate-200 p-2">
                {documents.map((doc) => {
                  const checked = selectedDocs.includes(doc.id);
                  return (
                    <label
                      key={doc.id}
                      className="flex cursor-pointer items-center gap-2 rounded px-1.5 py-1 text-xs text-slate-700 hover:bg-slate-50"
                    >
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={() =>
                          setSelectedDocs((prev) =>
                            checked ? prev.filter((id) => id !== doc.id) : [...prev, doc.id],
                          )
                        }
                        className="rounded border-slate-300 text-indigo-600"
                      />
                      <span className="truncate">{doc.title}</span>
                      <span className="ml-auto shrink-0 text-[10px] text-slate-400">
                        {doc.docType === "meeting" ? "会议" : "知识库"}
                      </span>
                    </label>
                  );
                })}
              </div>
            </Field>
          ) : null}
          <div className="flex flex-wrap gap-6 pt-1">
            <Toggle
              checked={autoRun}
              onChange={setAutoRun}
              label="生成后自动派发执行"
            />
            <Toggle
              checked={autoApprove}
              onChange={setAutoApprove}
              label="验收通过后自动完成"
            />
          </div>
        </div>
      </Modal>
    </>
  );
}
