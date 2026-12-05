import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  GitBranch,
  Loader2,
  MessageSquareMore,
  Sparkles,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  Bootstrap,
  DailyDigest,
  PlaybookItem,
  TaskItem,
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
  Toggle,
} from "../../components/ui";

export function DailyDigestBanner({
  refreshSignal,
  onSelectClarification,
  onOpenReviewFilter,
}: {
  refreshSignal: number;
  onSelectClarification: (taskId: string) => void;
  onOpenReviewFilter: () => void;
}) {
  const [digest, setDigest] = useState<DailyDigest | null>(null);
  const [collapsed, setCollapsed] = useState(false);

  const load = useCallback(async () => {
    try {
      setDigest(await api.getDailyDigest());
    } catch {
      // 简报加载失败不阻断任务工作台
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, refreshSignal]);

  if (!digest) return null;
  const clarificationItems = digest.waitingAction.filter(
    (item) => Boolean(item.clarificationQuestion),
  );
  const hasContent =
    digest.completed24h.length > 0 ||
    digest.waitingAction.length > 0 ||
    digest.quotaAlerts.length > 0 ||
    digest.activeTriggers > 0 ||
    digest.failedCount > 0;
  if (!hasContent) return null;

  return (
    <div className="rounded-2xl border border-indigo-200/80 bg-gradient-to-r from-indigo-50/70 via-white to-slate-50/70 px-4 py-3 shadow-sm">
      <div className="flex items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-3 text-xs">
          <span className="inline-flex items-center gap-1.5 font-semibold text-indigo-700">
            <Sparkles size={14} /> 司南主动简报
          </span>
          <span className="inline-flex items-center gap-1 text-emerald-700">
            <CheckCircle2 size={12} /> 24h 完成 {digest.completed24h.length}
          </span>
          {digest.waitingAction.length > 0 ? (
            <button
              type="button"
              onClick={onOpenReviewFilter}
              className="rounded-md bg-violet-100 px-2 py-0.5 text-[11px] font-medium text-violet-700 hover:bg-violet-200/70"
            >
              待你拍板 {digest.waitingAction.length}
            </button>
          ) : null}
          {clarificationItems.length > 0 ? (
            <span className="inline-flex items-center gap-1 rounded-md bg-amber-100 px-2 py-0.5 text-[11px] font-medium text-amber-800">
              <MessageSquareMore size={11} /> AI 提问 {clarificationItems.length}
            </span>
          ) : null}
          {digest.activeTriggers > 0 ? (
            <span className="inline-flex items-center gap-1 text-[11px] text-slate-500">
              <Clock size={11} /> 定时触发器 {digest.activeTriggers}
              {digest.nextTriggerAt ? `（下次 ${digest.nextTriggerAt.slice(5, 16)}）` : ""}
            </span>
          ) : null}
          {digest.quotaAlerts.length > 0 ? (
            <span className="inline-flex items-center gap-1 text-[11px] text-rose-600">
              <AlertTriangle size={11} /> 额度提醒 {digest.quotaAlerts.length}
            </span>
          ) : null}
        </div>
        <button
          type="button"
          onClick={() => setCollapsed((v) => !v)}
          className="rounded-md p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-600"
          title={collapsed ? "展开简报" : "收起简报"}
        >
          {collapsed ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
        </button>
      </div>

      {!collapsed ? (
        <div className="mt-2.5 grid gap-2 border-t border-indigo-100 pt-2.5 text-[11.5px] md:grid-cols-2">
          {clarificationItems.length > 0 ? (
            <div className="space-y-1">
              <p className="font-medium text-amber-800">需要你回复的 AI 提问</p>
              {clarificationItems.map((item) => (
                <div
                  key={item.id}
                  className="flex items-center justify-between gap-2 rounded-lg bg-amber-50/90 px-2.5 py-1.5"
                >
                  <span className="truncate text-amber-900">
                    「{item.title}」：{item.clarificationQuestion}
                  </span>
                  <button
                    type="button"
                    onClick={() => onSelectClarification(item.id)}
                    className="shrink-0 rounded bg-amber-600 px-2 py-0.5 text-[10.5px] font-medium text-white hover:bg-amber-700"
                  >
                    回复
                  </button>
                </div>
              ))}
            </div>
          ) : null}

          {digest.completed24h.length > 0 ? (
            <div className="space-y-1">
              <p className="font-medium text-slate-700">最近 24 小时交付成果</p>
              {digest.completed24h.slice(0, 3).map((item) => (
                <p key={item.id} className="truncate text-slate-500">
                  · <span className="text-slate-700">{item.title}</span>
                  {item.summary ? ` — ${item.summary}` : ""}
                </p>
              ))}
            </div>
          ) : null}

          {digest.quotaAlerts.length > 0 ? (
            <div className="space-y-1">
              <p className="font-medium text-rose-700">工具额度提醒</p>
              {digest.quotaAlerts.map((alert) => (
                <p key={alert.toolKey} className="truncate text-rose-600">
                  · {alert.toolName}：{alert.message}
                </p>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

export function PlaybookModal({
  open,
  onClose,
  bootstrap,
  notify,
  onCreated,
}: {
  open: boolean;
  onClose: () => void;
  bootstrap: Bootstrap;
  notify: (message: string, tone?: ToastTone) => void;
  onCreated: () => void;
}) {
  const [playbooks, setPlaybooks] = useState<PlaybookItem[]>([]);
  const [selectedId, setSelectedId] = useState("code_fix_pipeline");
  const [topic, setTopic] = useState("");
  const [workDir, setWorkDir] = useState("");
  const [tool, setTool] = useState("");
  const [verifyCmd, setVerifyCmd] = useState("");
  const [autoRun, setAutoRun] = useState(true);
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    if (!open) return;
    api
      .listPlaybooks()
      .then((list) => {
        setPlaybooks(list);
        if (list.length > 0) setSelectedId(list[0].id);
      })
      .catch(() => undefined);
  }, [open]);

  const handleRun = async () => {
    if (!topic.trim()) {
      notify("请填写流水线目标或主题", "error");
      return;
    }
    setSubmitting(true);
    try {
      const tasks = await api.runPlaybook({
        playbookId: selectedId,
        topic: topic.trim(),
        workDir: workDir.trim() || null,
        assignedTool: tool || null,
        verifyCmd: verifyCmd.trim() || null,
        autoRun,
      });
      notify(`已创建 ${tasks.length} 个串联流水线任务`, "success");
      setTopic("");
      onCreated();
      onClose();
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="一键拉起 Playbook 流水线"
      description="自动创建带前置依赖链（depends_on）的多阶段任务，上一步结论自动注入下一步上下文"
      width="max-w-2xl"
      footer={
        <>
          <SecondaryButton onClick={onClose}>取消</SecondaryButton>
          <PrimaryButton onClick={() => void handleRun()} disabled={submitting}>
            {submitting ? (
              <Loader2 size={13} className="animate-spin" />
            ) : (
              <GitBranch size={13} />
            )}
            启动流水线
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-4">
        <div className="grid gap-2">
          {playbooks.map((pb) => (
            <button
              key={pb.id}
              type="button"
              onClick={() => setSelectedId(pb.id)}
              className={cn(
                "rounded-xl border p-3 text-left transition",
                selectedId === pb.id
                  ? "border-indigo-500 bg-indigo-50/70"
                  : "border-slate-200 hover:bg-slate-50",
              )}
            >
              <div className="text-xs font-semibold text-slate-800">{pb.name}</div>
              <p className="mt-0.5 text-[11px] text-slate-500">{pb.description}</p>
              <div className="mt-2 flex flex-wrap gap-1.5">
                {pb.steps.map((step, idx) => (
                  <span
                    key={idx}
                    className="rounded bg-white px-2 py-0.5 text-[10px] text-slate-600 ring-1 ring-inset ring-slate-200"
                  >
                    {step.title}
                  </span>
                ))}
              </div>
            </button>
          ))}
        </div>

        <Field label="流水线目标 / 主题">
          <input
            value={topic}
            onChange={(e) => setTopic(e.target.value)}
            placeholder="例如：修复 ERP 财务对账金额精度误差并补全单测"
            className={inputClass}
          />
        </Field>

        <div className="grid grid-cols-2 gap-3">
          <Field label="指定 CLI 工具（留空自动路由）">
            <select
              value={tool}
              onChange={(e) => setTool(e.target.value)}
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
          <Field label="自动验收命令（可选，用于代码实现阶段）">
            <input
              value={verifyCmd}
              onChange={(e) => setVerifyCmd(e.target.value)}
              placeholder="如 cargo test 或 npm test"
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

        <Toggle
          checked={autoRun}
          onChange={setAutoRun}
          label="所有阶段开启主动巡检自动执行（按依赖链依次接力）"
        />
      </div>
    </Modal>
  );
}

export function ClarificationModal({
  task,
  busy,
  onClose,
  onSubmit,
}: {
  task: TaskItem;
  busy: boolean;
  onClose: () => void;
  onSubmit: (answer: string, dispatchNow: boolean) => void;
}) {
  const [answer, setAnswer] = useState("");
  const [dispatchNow, setDispatchNow] = useState(true);

  return (
    <Modal
      open
      onClose={onClose}
      title="回复 AI 澄清问题"
      description={`任务「${task.title}」在执行过程中遇到需要你确认的决策`}
      width="max-w-lg"
      footer={
        <>
          <SecondaryButton onClick={onClose}>稍后处理</SecondaryButton>
          <PrimaryButton
            onClick={() => onSubmit(answer, dispatchNow)}
            disabled={busy || !answer.trim()}
          >
            {busy ? <Loader2 size={13} className="animate-spin" /> : null}
            提交回复并恢复
          </PrimaryButton>
        </>
      }
    >
      <div className="space-y-3">
        <div className="rounded-xl border border-amber-200 bg-amber-50/80 p-3 text-xs leading-5 text-amber-900">
          {task.clarificationQuestion}
        </div>
        <Field label="你的答复（将自动注入上下文供 AI 继续执行）">
          <textarea
            autoFocus
            value={answer}
            onChange={(e) => setAnswer(e.target.value)}
            rows={4}
            placeholder="写下你的选择或补充约束…"
            className={textareaClass}
          />
        </Field>
        <Toggle
          checked={dispatchNow}
          onChange={setDispatchNow}
          label="提交后立即重新派发任务"
        />
      </div>
    </Modal>
  );
}
