import {KnowledgeHealth} from "../../components/doc-workbench/KnowledgeHealth";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  BookOpen,
  Check,
  CheckCircle2,
  ClipboardCheck,
  ExternalLink,
  FileText,
  Loader2,
  RefreshCw,
  Search,
  ShieldCheck,
  X,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  CanonicalFact,
  ConflictTicket,
  TaskItem,
  ToastTone,
} from "../../lib/types";
import { cn, errText } from "../../lib/utils";
import {
  inputClass,
  Modal,
  PrimaryButton,
  SecondaryButton,
} from "../../components/ui";

type InboxTab = "conflicts" | "tasks" | "facts";

const SEVERITY_STYLES: Record<string, { label: string; cls: string }> = {
  high: { label: "高危冲突", cls: "bg-rose-100 text-rose-700 border-rose-200" },
  warn: { label: "待裁决", cls: "bg-amber-100 text-amber-800 border-amber-200" },
  info: { label: "提示", cls: "bg-sky-100 text-sky-700 border-sky-200" },
};

const TICKET_STATUS_LABELS: Record<string, string> = {
  open: "待裁决",
  accepted_new: "已采纳新值",
  kept_old: "已保留旧值",
  dismissed: "已忽略",
};

interface Props {
  open: boolean;
  onClose: () => void;
  notify: (message: string, tone?: ToastTone) => void;
  onOpenTaskDetail: (task: TaskItem) => void;
  onOpenTaskReview: (task: TaskItem) => void;
  onChanged: () => void;
}

export function ReviewInboxModal({
  open,
  onClose,
  notify,
  onOpenTaskDetail,
  onOpenTaskReview,
  onChanged,
}: Props) {
  const [tab, setTab] = useState<InboxTab>("conflicts");
  const [loading, setLoading] = useState(false);

  const [ticketFilter, setTicketFilter] = useState<"open" | "all">("open");
  const [tickets, setTickets] = useState<ConflictTicket[]>([]);
  const [ticketNotes, setTicketNotes] = useState<Record<string, string>>({});
  const [busyTicketId, setBusyTicketId] = useState("");

  const [reviewTasks, setReviewTasks] = useState<TaskItem[]>([]);
  const [busyTaskId, setBusyTaskId] = useState("");
  const [expandedTaskId, setExpandedTaskId] = useState<string | null>(null);
  const [evidenceCache, setEvidenceCache] = useState<
    Record<string, { loading: boolean; resultMd?: string; reviewMd?: string }>
  >({});

  const [facts, setFacts] = useState<CanonicalFact[]>([]);
  const [factQuery, setFactQuery] = useState("");

  const [taskIndex,setTaskIndex]=useState(0);
  const [ticketIndex,setTicketIndex]=useState(0);
  const [reviewTotal,setReviewTotal]=useState(0);
  const [moreTickets,setMoreTickets]=useState(false);
  const [openTicketCount,setOpenTicketCount]=useState(0);
  const seq=useRef(0);
  const loadAll = useCallback(async () => {
    const generation=++seq.current;
    setLoading(true);
    try {
      const [ticketList, taskPage, factList, summary] = await Promise.all([
        api.listConflictTickets(ticketFilter, 101,ticketIndex*100),
        api.listTasks({ status: "waiting_review", limit: 100, offset: taskIndex*100 }),
        api.listCanonicalFacts({ status: "active", limit: 100 }),
        api.getReviewInboxSummary(),
      ]);
      if(generation!==seq.current) return;
      setOpenTicketCount(summary.openConflictCount);
      setReviewTotal(taskPage.total);
      setMoreTickets(ticketList.length>100);
      setTickets(ticketList.slice(0,100));
      if(!ticketList.length && ticketIndex) setTicketIndex(ticketIndex-1);
      if(!taskPage.items.length && taskIndex) setTaskIndex(taskIndex-1);
      setReviewTasks(taskPage.items);
      setFacts(factList);
    } catch (error) {
      notify(`加载审核收件箱失败：${errText(error)}`, "error");
    } finally {
      if(generation===seq.current)setLoading(false);
    }
  }, [notify, ticketFilter,taskIndex,ticketIndex]);

  useEffect(() => {
    if (open) {
      void loadAll();
    }
  }, [open, loadAll]);

  const filteredFacts = useMemo(() => {
    const q = factQuery.trim().toLowerCase();
    if (!q) return facts;
    return facts.filter(
      (f) =>
        f.subjectKey.toLowerCase().includes(q) ||
        f.predicate.toLowerCase().includes(q) ||
        f.factValue.toLowerCase().includes(q) ||
        f.sourceRelPath.toLowerCase().includes(q),
    );
  }, [facts, factQuery]);

  const handleResolveTicket = async (
    ticket: ConflictTicket,
    decision: "accept_new" | "keep_old" | "dismiss",
  ) => {
    setBusyTicketId(ticket.id);
    try {
      const note = ticketNotes[ticket.id]?.trim() || null;
      const res = await api.resolveConflictTicket(ticket.id, decision, note);
      const label =
        decision === "accept_new"
          ? `已采纳新值（L1 升级至 v${res.canonicalFact?.version ?? 1}）`
          : decision === "keep_old"
            ? "已保留现行 L1 值"
            : "已忽略该冲突工单";
      notify(`「${ticket.subjectKey}」${label}`, "success");
      await loadAll();
      onChanged();
    } catch (error) {
      notify(`裁决失败：${errText(error)}`, "error");
    } finally {
      setBusyTicketId("");
    }
  };

  const handleToggleEvidence = async (task: TaskItem) => {
    if (expandedTaskId === task.id) {
      setExpandedTaskId(null);
      return;
    }
    setExpandedTaskId(task.id);
    if (evidenceCache[task.id] && !evidenceCache[task.id].loading) {
      return;
    }
    setEvidenceCache((prev) => ({ ...prev, [task.id]: { loading: true } }));
    let resultMd: string | undefined;
    let reviewMd: string | undefined;
    try {
      resultMd = await api.readTaskArtifact(task.id, "RESULT.md");
    } catch {
      resultMd = undefined;
    }
    try {
      reviewMd = await api.readTaskArtifact(task.id, "REVIEW.md");
    } catch {
      reviewMd = undefined;
    }
    setEvidenceCache((prev) => ({
      ...prev,
      [task.id]: { loading: false, resultMd, reviewMd },
    }));
  };

  const handleQuickApproveTask = async (task: TaskItem) => {
    setBusyTaskId(task.id);
    try {
      const warning=await api.reviewTask(task.id, true, "经统一审核收件箱验收通过", false,task.revision);
      if(warning)notify("验收通过。"+warning,"error");
      else notify(`任务「${task.title}」已验收通过`, "success");
      await loadAll();
      onChanged();
    } catch (error) {
      notify(`审批失败：${errText(error)}`, "error");
    } finally {
      setBusyTaskId("");
    }
  };

  const handleOpenSourceDoc = (relPath: string) => {
    api.openDocument(relPath).catch((err) => notify(errText(err), "error"));
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="统一审核收件箱"
      description="集中裁决 L1/L2 业务事实冲突工单、验收待审任务证据报告并查阅已核验业务事实"
      width="max-w-4xl"
      footer={
        <div className="flex w-full items-center justify-between">
          <KnowledgeHealth review/>
          <SecondaryButton onClick={() => void loadAll()} disabled={loading}>
            <RefreshCw size={13} className={loading ? "animate-spin" : ""} /> 刷新
          </SecondaryButton>
          {tab!=="facts" && <div className="flex items-center gap-2 text-xs">
          <SecondaryButton disabled={loading||!(tab==="tasks"?taskIndex:ticketIndex)} onClick={()=>tab==="tasks"?setTaskIndex(taskIndex-1):setTicketIndex(ticketIndex-1)}>上一页</SecondaryButton>
          第 {(tab==="tasks"?taskIndex:ticketIndex)+1} 页
          <SecondaryButton disabled={loading||(tab==="tasks"?(taskIndex+1)*100>=reviewTotal:!moreTickets)} onClick={()=>tab==="tasks"?setTaskIndex(taskIndex+1):setTicketIndex(ticketIndex+1)}>下一页</SecondaryButton>
          </div>}
          <SecondaryButton onClick={onClose}>关闭</SecondaryButton>
        </div>
      }
    >
      <div className="space-y-4">
        <div className="flex items-center gap-1 rounded-xl bg-slate-100 p-1">
          <button
            type="button"
            onClick={() => setTab("conflicts")}
            className={cn(
              "flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-1.5 text-xs transition",
              tab === "conflicts"
                ? "bg-white font-medium text-slate-900 shadow-sm"
                : "text-slate-500 hover:text-slate-700",
            )}
          >
            <AlertTriangle size={13} />
            事实冲突工单
            {openTicketCount > 0 ? (
              <span className="rounded-full bg-rose-100 px-1.5 py-0.5 text-[10px] font-semibold text-rose-700">
                {openTicketCount}
              </span>
            ) : null}
          </button>
          <button
            type="button"
            onClick={() => setTab("tasks")}
            className={cn(
              "flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-1.5 text-xs transition",
              tab === "tasks"
                ? "bg-white font-medium text-slate-900 shadow-sm"
                : "text-slate-500 hover:text-slate-700",
            )}
          >
            <ClipboardCheck size={13} />
            待审任务证据
            {reviewTotal > 0 ? (
              <span className="rounded-full bg-amber-100 px-1.5 py-0.5 text-[10px] font-semibold text-amber-800">
                {reviewTotal}
              </span>
            ) : null}
          </button>
          <button
            type="button"
            onClick={() => setTab("facts")}
            className={cn(
              "flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-1.5 text-xs transition",
              tab === "facts"
                ? "bg-white font-medium text-slate-900 shadow-sm"
                : "text-slate-500 hover:text-slate-700",
            )}
          >
            <ShieldCheck size={13} />
            L1 规范事实库
            <span className="rounded-full bg-slate-200/80 px-1.5 py-0.5 text-[10px] text-slate-600">
              {facts.length}
            </span>
          </button>
        </div>

        {loading ? (
          <div className="flex justify-center py-14 text-slate-400">
            <Loader2 className="animate-spin" size={20} />
          </div>
        ) : tab === "conflicts" ? (
          <div className="space-y-3">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-1">
                {([
                  ["open", "仅看待裁决"],
                  ["all", "全部记录"],
                ] as const).map(([key, label]) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => {setTicketIndex(0);setTicketFilter(key)}}
                    className={cn(
                      "rounded-md px-2.5 py-1 text-[11px] transition",
                      ticketFilter === key
                        ? "bg-slate-900 font-medium text-white"
                        : "bg-slate-100 text-slate-600 hover:bg-slate-200",
                    )}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <span className="text-[11px] text-slate-400">
                仅原文引用核验通过的异值候选才会生成冲突工单
              </span>
            </div>

            {tickets.length === 0 ? (
              <div className="rounded-xl border border-dashed border-slate-200 py-10 text-center text-xs text-slate-400">
                当前没有{ticketFilter === "open" ? "待裁决的" : ""}事实冲突工单。
              </div>
            ) : (
              <div className="max-h-[430px] space-y-3 overflow-y-auto pr-1">
                {tickets.map((ticket) => {
                  const sev = SEVERITY_STYLES[ticket.severity] ?? SEVERITY_STYLES.warn;
                  const isOpen = ticket.status === "open";
                  const isBusy = busyTicketId === ticket.id;
                  return (
                    <div
                      key={ticket.id}
                      className={cn(
                        "rounded-xl border p-3.5 text-xs space-y-2.5",
                        isOpen
                          ? "border-amber-200 bg-amber-50/40"
                          : "border-slate-200 bg-slate-50/60 opacity-85",
                      )}
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span
                            className={cn(
                              "rounded border px-1.5 py-0.5 text-[10px] font-medium",
                              sev.cls,
                            )}
                          >
                            {sev.label}
                          </span>
                          <code className="rounded bg-slate-900/5 px-1.5 py-0.5 font-mono text-[11px] font-semibold text-slate-800">
                            {ticket.subjectKey}
                          </code>
                          <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-600">
                            {TICKET_STATUS_LABELS[ticket.status] ?? ticket.status}
                          </span>
                        </div>
                        <span className="text-[10px] text-slate-400">{ticket.createdAt}</span>
                      </div>

                      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                        <div className="rounded-lg border border-slate-200 bg-white p-2.5">
                          <div className="text-[10px] font-medium text-slate-400">现行 L1 值</div>
                          <div className="mt-1 font-medium text-slate-800">
                            {ticket.existingValue}
                          </div>
                        </div>
                        <div className="rounded-lg border border-indigo-200 bg-indigo-50/50 p-2.5">
                          <div className="text-[10px] font-medium text-indigo-600">
                            新候选值（待裁决）
                          </div>
                          <div className="mt-1 font-semibold text-indigo-950">
                            {ticket.candidateValue}
                          </div>
                        </div>
                      </div>

                      <div className="rounded-lg border border-slate-200/80 bg-white/90 px-2.5 py-2 text-[11px] text-slate-600">
                        <div className="flex items-center justify-between gap-2">
                          <span className="inline-flex items-center gap-1 font-medium text-slate-500">
                            <BookOpen size={11} /> 已核验原文引用
                          </span>
                          <button
                            type="button"
                            onClick={() => handleOpenSourceDoc(ticket.sourceRelPath)}
                            className="inline-flex items-center gap-1 text-[10.5px] font-medium text-indigo-600 hover:text-indigo-700"
                          >
                            {ticket.sourceRelPath}
                            <ExternalLink size={10} />
                          </button>
                        </div>
                        <p className="mt-1 border-l-2 border-indigo-300 pl-2 italic text-slate-700">
                          “{ticket.sourceQuote}”
                        </p>
                      </div>

                      {isOpen ? (
                        <div className="flex flex-wrap items-center gap-2 pt-0.5">
                          <input
                            value={ticketNotes[ticket.id] ?? ""}
                            onChange={(e) =>
                              setTicketNotes((prev) => ({
                                ...prev,
                                [ticket.id]: e.target.value,
                              }))
                            }
                            placeholder="可选：填写裁决依据备注…"
                            className={cn(inputClass, "h-8 min-w-[180px] flex-1 text-xs")}
                          />
                          <PrimaryButton
                            disabled={isBusy}
                            onClick={() => void handleResolveTicket(ticket, "accept_new")}
                            className="h-8 px-2.5 text-[11px]"
                          >
                            {isBusy ? (
                              <Loader2 size={12} className="animate-spin" />
                            ) : (
                              <Check size={12} />
                            )}
                            采纳新值
                          </PrimaryButton>
                          <SecondaryButton
                            disabled={isBusy}
                            onClick={() => void handleResolveTicket(ticket, "keep_old")}
                            className="h-8 px-2.5 text-[11px]"
                          >
                            保留旧值
                          </SecondaryButton>
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={() => void handleResolveTicket(ticket, "dismiss")}
                            className="inline-flex h-8 items-center gap-1 rounded-lg px-2 text-[11px] text-slate-500 hover:bg-slate-200/70 hover:text-slate-700"
                          >
                            <X size={12} /> 忽略
                          </button>
                        </div>
                      ) : ticket.resolutionNote ? (
                        <p className="text-[11px] text-slate-500">
                          裁决备注：{ticket.resolutionNote}（{ticket.resolvedBy ?? "human"} ·{" "}
                          {ticket.resolvedAt ?? ""}）
                        </p>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        ) : tab === "tasks" ? (
          <div className="space-y-3">
            {reviewTasks.length === 0 ? (
              <div className="rounded-xl border border-dashed border-slate-200 py-10 text-center text-xs text-slate-400">
                当前没有处于待审核（waiting_review）状态的任务。
              </div>
            ) : (
              <div className="max-h-[450px] space-y-3 overflow-y-auto pr-1">
                {reviewTasks.map((task) => {
                  const expanded = expandedTaskId === task.id;
                  const ev = evidenceCache[task.id];
                  const isBusy = busyTaskId === task.id;
                  return (
                    <div
                      key={task.id}
                      className="rounded-xl border border-slate-200 bg-white p-3.5 text-xs space-y-2.5"
                    >
                      <div className="flex flex-wrap items-start justify-between gap-2">
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="font-semibold text-slate-900">{task.title}</span>
                            {task.clarificationQuestion ? (
                              <span className="rounded bg-amber-100 px-1.5 py-0.5 text-[10px] font-medium text-amber-800">
                                等待人工澄清
                              </span>
                            ) : null}
                            {(task.reworkCount ?? 0) > 0 ? (
                              <span className="rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] font-medium text-indigo-700">
                                返工 {task.reworkCount}/{task.maxReworks ?? 2}
                              </span>
                            ) : null}
                          </div>
                          {task.reviewNote ? (
                            <p className="line-clamp-2 text-[11px] text-slate-600">
                              审核备注：{task.reviewNote}
                            </p>
                          ) : null}
                          <p className="text-[10px] text-slate-400">
                            更新于 {task.updatedAt}
                            {task.workDir ? ` · 目录 ${task.workDir}` : ""}
                          </p>
                        </div>

                        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                          <SecondaryButton
                            onClick={() => void handleToggleEvidence(task)}
                            className="h-7 px-2 text-[11px]"
                          >
                            <FileText size={12} />
                            {expanded ? "收起证据" : "预览证据"}
                          </SecondaryButton>
                          <SecondaryButton
                            onClick={() => {
                              onClose();
                              onOpenTaskDetail(task);
                            }}
                            className="h-7 px-2 text-[11px]"
                          >
                            详情抽屉
                          </SecondaryButton>
                          <SecondaryButton
                            onClick={() => {
                              onClose();
                              onOpenTaskReview(task);
                            }}
                            className="h-7 px-2 text-[11px]"
                          >
                                                          {task.clarificationQuestion?'回复并继续':'完整审核'}
                          </SecondaryButton>
                          {!task.clarificationQuestion ? (
                            <PrimaryButton
                              disabled={isBusy}
                              onClick={() => void handleQuickApproveTask(task)}
                              className="h-7 px-2.5 text-[11px]"
                            >
                              {isBusy ? (
                                <Loader2 size={12} className="animate-spin" />
                              ) : (
                                <CheckCircle2 size={12} />
                              )}
                              通过
                            </PrimaryButton>
                          ) : null}
                        </div>
                      </div>

                      {expanded ? (
                        <div className="rounded-lg border border-slate-200 bg-slate-50 p-3 space-y-2">
                          {ev?.loading ? (
                            <div className="flex items-center gap-2 text-slate-400">
                              <Loader2 size={13} className="animate-spin" /> 正在读取 RESULT.md /
                              REVIEW.md…
                            </div>
                          ) : (
                            <>
                              {ev?.resultMd ? (
                                <div>
                                  <div className="mb-1 text-[10.5px] font-semibold text-slate-600">
                                    交付结论（RESULT.md）
                                  </div>
                                  <pre className="max-h-40 overflow-y-auto whitespace-pre-wrap rounded bg-white p-2 font-mono text-[11px] leading-5 text-slate-700 border border-slate-200/70">
                                    {ev.resultMd}
                                  </pre>
                                </div>
                              ) : (
                                <p className="text-[11px] text-slate-400">
                                  未找到 RESULT.md，可点击「详情抽屉」查看其他交付文件。
                                </p>
                              )}
                              {ev?.reviewMd ? (
                                <div>
                                  <div className="mb-1 text-[10.5px] font-semibold text-indigo-700">
                                    数字员工审查报告（REVIEW.md）
                                  </div>
                                  <pre className="max-h-36 overflow-y-auto whitespace-pre-wrap rounded bg-white p-2 font-mono text-[11px] leading-5 text-slate-700 border border-indigo-100">
                                    {ev.reviewMd}
                                  </pre>
                                </div>
                              ) : null}
                            </>
                          )}
                        </div>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        ) : (
          <div className="space-y-3">
            <div className="relative">
              <Search
                size={13}
                className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-slate-400"
              />
              <input
                value={factQuery}
                onChange={(e) => setFactQuery(e.target.value)}
                placeholder="搜索 L1 主题键、规则名、取值或来源文档…"
                className={cn(inputClass, "pl-8 text-xs")}
              />
            </div>

            {filteredFacts.length === 0 ? (
              <div className="rounded-xl border border-dashed border-slate-200 py-10 text-center text-xs text-slate-400">
                暂无已核验的 L1 规范业务事实。运行资料清洗任务调用 MCP{" "}
                <code>submit_fact_candidate</code> 后会自动沉淀到这里。
              </div>
            ) : (
              <div className="max-h-[420px] space-y-2 overflow-y-auto pr-1">
                {filteredFacts.map((fact) => (
                  <div
                    key={fact.id}
                    className="rounded-xl border border-slate-200 bg-white p-3 text-xs space-y-1.5"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <code className="rounded bg-emerald-50 px-1.5 py-0.5 font-mono text-[11px] font-semibold text-emerald-800">
                          {fact.subjectKey}
                        </code>
                        {fact.predicate ? (
                          <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10.5px] text-slate-600">
                            {fact.predicate}
                          </span>
                        ) : null}
                        <span className="rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] font-medium text-indigo-700">
                          v{fact.version}
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={() => handleOpenSourceDoc(fact.sourceRelPath)}
                        className="inline-flex items-center gap-1 text-[10.5px] text-indigo-600 hover:text-indigo-700"
                      >
                        {fact.sourceRelPath}
                        <ExternalLink size={10} />
                      </button>
                    </div>
                    <p className="font-medium text-slate-900">{fact.factValue}</p>
                    <p className="border-l-2 border-slate-200 pl-2 text-[11px] italic text-slate-500">
                      “{fact.sourceQuote}”
                    </p>
                    <p className="text-[10px] text-slate-400">
                      核准来源：{fact.approvedBy} · 更新于 {fact.updatedAt}
                      {fact.workDir ? ` · 目录 ${fact.workDir}` : ""}
                    </p>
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
