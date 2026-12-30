import { useCallback, useEffect, useRef, useState } from "react";
import {
  Activity,
  BookOpenCheck,
  ChevronLeft,
  Globe2,
  Search,
  ShieldCheck,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import {
  knowledge,
  labels,
  matches,
  refreshSite,
  type Row,
  type Trust,
  type Detail,
  type Inventory,
} from "../../lib/knowledge";
import { cn, errText } from "../../lib/utils";
import {
  Modal,
  PrimaryButton,
  SecondaryButton,
  inputClass,
  textareaClass,
} from "../ui";
import { useConfirm } from "../../lib/confirm";

const colors: Record<Trust, string> = {
  confirmed: "bg-emerald-50 text-emerald-800",
  reference: "bg-sky-50 text-sky-800",
  pending: "bg-amber-50 text-amber-800",
  conflict: "bg-rose-50 text-rose-800",
  expired: "bg-slate-100 text-slate-600",
};
function Badge({ status }: { status: Trust }) {
  return (
    <span
      className={cn(
        "inline-flex shrink-0 rounded-md px-2 py-1 text-xs",
        colors[status],
      )}
    >
      {labels[status]}
    </span>
  );
}

export function KnowledgeHealth({ review = false }: { review?: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <SecondaryButton onClick={() => setOpen(true)}>
        <Activity size={14} />
        {review ? "知识复核" : "健康检查"}
      </SecondaryButton>
      {open && <HealthPanel review={review} close={() => setOpen(false)} />}
    </>
  );
}

function HealthPanel({
  review,
  close,
}: {
  review: boolean;
  close: () => void;
}) {
  const confirm = useConfirm();
  const [tab, setTab] = useState(review ? "复核" : "资料");
  const [data, setData] = useState<Inventory>();
  const [row, setRow] = useState<Row>();
  const [detail, setDetail] = useState<Detail>();
  const [status, setStatus] = useState("");
  const [keyword, setKeyword] = useState("");
  const [limit, setLimit] = useState(60);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [expires, setExpires] = useState("");
  const [reasons, setReasons] = useState<Record<string, string>>({});
  const [published, setPublished] = useState("");
  const [topic, setTopic] = useState("");
  const [url, setUrl] = useState("");
  const [startPage, setStartPage] = useState(1);
  const [line, setLine] = useState(0);
  const [version, setVersion] = useState<number>();
  const [history, setHistory] = useState("");
  const [query, setQuery] = useState("");
  const [batch, setBatch] = useState(false);
  const paused = useRef(false);
  const load = useCallback(async () => {
    const next = await knowledge<Inventory>("list");
    setData(next);
    return next;
  }, []);
  useEffect(() => {
    void load().catch((e) => setError(errText(e)));
    return () => {
      paused.current = true;
    };
  }, [load]);
  const docs = data?.docs ?? [];
  const candidates = data?.candidates ?? [];
  const rows = docs.filter((d) => matches(d, status, keyword));
  const run = async (fn: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError("");
    setMessage("");
    try {
      await fn();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
      setBatch(false);
    }
  };
  const select = async (d: Row) => {
    const info = await knowledge<Detail>("detail", { doc: d.doc });
    setDetail(info);
    setRow({ ...d, version: info.version });
    setLine(0);
    setStartPage(1);
    setNote("");
    setExpires("");
    setVersion(undefined);
    setHistory("");
    setQuery("");
    setLimit(60);
  };
  const save = async (
    action: string,
    input: Record<string, unknown>,
    text: string,
  ) => {
    if (
      !(await confirm({
        title: text,
        message: row
          ? row.title +
            " · 版本 " +
            row.version +
            " · " +
            (line ? "第 " + line + " 行" : "全文")
          : text,
        confirmLabel: "确认",
      }))
    )
      return;
    await knowledge(action, {
      doc: row?.doc,
      version: row?.version,
      line,
      last: detail?.reviews.find((r) => r.version === row?.version)?.id ?? 0,
      note,
      expires,
      ...input,
    });
    const next = await load();
    const selected = next.docs.find((d) => d.doc === row?.doc);
    if (selected) await select(selected);
    setMessage(text + "已保存");
    setNote("");
  };
  const check = async (items: Row[]) => {
    if (!items.length) return;
    if (
      !(await confirm({
        title: "核对 " + items.length + " 篇资料",
        message:
          "仅比对已批准的本地依据和已缓存的授权原文，预计新增模型用量 0 Token。未命中或涉及关键业务的内容留待本人确认。",
        confirmLabel: "开始核对",
      }))
    )
      return;
    paused.current = false;
    setBatch(true);
    let count = 0,
      done = 0;
    const failures: string[] = [];
    for (const d of items) {
      if (paused.current) break;
      try {
        count += (
          await knowledge<{ count: number }>("verify", {
            doc: d.doc,
            version: d.version,
          })
        ).count;
      } catch (e) {
        failures.push(d.title + " · " + errText(e));
      }
      setMessage(
        "已检查 " +
          ++done +
          " / " +
          items.length +
          " 篇，自动核实 " +
          count +
          " 条。",
      );
    }
    if (paused.current)
      setMessage((v) => v + " 已暂停，可再次核对并复用已有结果。");
    if (failures.length)
      setError(
        failures.length + " 篇需处理 · " + failures.slice(0, 3).join(" / "),
      );
    const next = await load();
    const selected = next.docs.find((d) => d.doc === row?.doc);
    if (selected) await select(selected);
  };
  const filtered =
    detail?.lines.filter(
      (l) =>
        !query ||
        l[1].toLowerCase().includes(query.toLowerCase()) ||
        String(l[0]) === query,
    ) ?? [];
  const siteList = data?.sites ?? [];
  const tabs = [
    ["资料", Activity],
    ["复核", BookOpenCheck],
    ["权威网站", Globe2],
  ] as const;
  return (
    <Modal
      open
      width="max-w-5xl"
      title={row ? "来源与版本" : "知识库健康检查"}
      description={
        row
          ? row.title + " · 版本 " + row.version
          : "本地检测 · 数字员工按需核实 · 关键变化由你确认"
      }
      onClose={() => {
        if (!busy) close();
      }}
      footer={
        <>
          {batch && (
            <SecondaryButton
              onClick={() => {
                paused.current = true;
              }}
            >
              暂停
            </SecondaryButton>
          )}
          {row && (
            <SecondaryButton
              disabled={busy}
              onClick={() => {
                setRow(undefined);
                setDetail(undefined);
                setNote("");
                setExpires("");
                setMessage("");
                setError("");
                setLimit(60);
              }}
            >
              <ChevronLeft size={14} />
              返回列表
            </SecondaryButton>
          )}
          <SecondaryButton disabled={busy} onClick={close}>
            关闭
          </SecondaryButton>
        </>
      }
    >
      <div className="space-y-4 text-sm text-slate-700">
        {error && (
          <div
            role="alert"
            className="break-all rounded-lg bg-rose-50 p-3 text-rose-800"
          >
            {error}
          </div>
        )}
        {message && (
          <p
            role="status"
            className="rounded-lg bg-indigo-50 p-3 text-indigo-800"
          >
            {message}
          </p>
        )}
        {!data && !error && <p>正在核对本地记录…</p>}
        {data && !row && (
          <>
            <div className="flex flex-wrap gap-2 border-b pb-3">
              {tabs.map(([name, Icon]) => (
                <button
                  key={name}
                  disabled={busy}
                  onClick={() => {
                    setTab(name);
                    setNote("");
                    setError("");
                    setMessage("");
                    setExpires("");
                  }}
                  className={cn(
                    "inline-flex items-center gap-2 rounded-lg px-3 py-2",
                    name === tab
                      ? "bg-indigo-600 text-white"
                      : "hover:bg-slate-100",
                  )}
                >
                  <Icon size={15} />
                  {name}{" "}
                  {name === "资料"
                    ? docs.length
                    : name === "复核"
                      ? candidates.length
                      : siteList.length}
                </button>
              ))}
              <SecondaryButton
                className="ml-auto"
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    await load();
                  })
                }
              >
                刷新
              </SecondaryButton>
            </div>
            {tab === "资料" && (
              <>
                <div className="grid grid-cols-6 gap-2">
                  {[...Object.keys(labels), "fault"].map((k) => (
                    <button
                      key={k}
                      className={cn(
                        "rounded-xl border p-3 text-left",
                        status === k
                          ? "border-indigo-500 bg-indigo-50"
                          : "border-slate-200",
                      )}
                      onClick={() => {
                        setStatus(status === k ? "" : k);
                        setLimit(60);
                      }}
                    >
                      <span className="text-xs">
                        {k === "fault" ? "读取异常" : labels[k as Trust]}
                      </span>
                      <b className="mt-1 block text-lg tabular-nums">
                        {docs.filter((d) => matches(d, k, "")).length}
                      </b>
                    </button>
                  ))}
                </div>
                <div className="flex items-center gap-2">
                  <Search size={16} />
                  <input
                    className={inputClass}
                    placeholder="标题、项目、路径或来源"
                    value={keyword}
                    onChange={(e) => {
                      setKeyword(e.target.value);
                      setLimit(60);
                    }}
                  />
                  <SecondaryButton
                    disabled={!rows.length || busy}
                    className="shrink-0"
                    onClick={() => void run(() => check(rows))}
                  >
                    核对{keyword || status ? "筛选结果" : "全库"}（{rows.length}
                    ）
                  </SecondaryButton>
                </div>
                <div className="divide-y">
                  {rows.slice(0, limit).map((d) => (
                    <button
                      key={d.doc}
                      disabled={busy}
                      onClick={() => void run(() => select(d))}
                      className="flex w-full items-center gap-3 rounded-lg px-2 py-3 text-left hover:bg-slate-50"
                    >
                      <Badge status={d.status} />
                      <span className="min-w-0 flex-1">
                        <b className="block truncate">{d.title}</b>
                        <span className="block truncate text-xs text-slate-500">
                          {d.project ?? "未归属"} · {d.source || d.path}
                        </span>
                      </span>
                      {d.authority && (
                        <ShieldCheck className="text-emerald-600" size={16} />
                      )}
                      <span className="text-xs text-amber-800">{d.fault}</span>
                      <span className="text-xs text-slate-500">
                        版本 {d.version}
                      </span>
                    </button>
                  ))}
                </div>
                {!rows.length && <p>没有符合条件的资料。</p>}
                {rows.length > limit && (
                  <SecondaryButton onClick={() => setLimit((n) => n + 60)}>
                    显示更多
                  </SecondaryButton>
                )}
              </>
            )}
            {tab === "复核" && (
              <>
                <p>
                  这里显示数字员工提交、有原文引句的待核事实。已有冲突请回到审核收件箱裁决。
                </p>
                {!candidates.length && (
                  <p>没有待核候选。其他未核资料可在“资料”中按状态筛选。</p>
                )}
                {candidates.map((a) => (
                  <div key={a.id} className="space-y-2 rounded-xl border p-4">
                    <b>
                      {a.subject} · {a.value}
                    </b>
                    <p className="break-all text-xs text-slate-500">
                      {a.source} · 版本 {a.version}
                    </p>
                    <blockquote className="border-l-2 border-indigo-400 pl-3">
                      {a.quote}
                    </blockquote>
                    <input
                      placeholder="填写本人确认依据"
                      className={inputClass}
                      value={reasons[a.id] ?? ""}
                      onChange={(e) =>
                        setReasons({ ...reasons, [a.id]: e.target.value })
                      }
                    />
                    <SecondaryButton
                      disabled={busy || !reasons[a.id]?.trim()}
                      onClick={() =>
                        void run(async () => {
                          await save(
                            "candidate",
                            {
                              candidate: a.id,
                              doc: a.doc,
                              version: a.version,
                              note: reasons[a.id],
                            },
                            "确认事实 " + a.subject + " · " + a.value,
                          );
                        })
                      }
                    >
                      核实并采纳
                    </SecondaryButton>
                  </div>
                ))}
              </>
            )}
            {tab === "权威网站" && (
              <>
                <p className="text-xs leading-5">
                  仅访问你指定的公开原文地址。仅限
                  HTTPS，不携带搜索词、附件或客户资料，不跟随跳转。请勿填入带有客户信息的地址。
                </p>
                <div className="space-y-3 rounded-xl border p-4">
                  <input
                    className={inputClass}
                    aria-label="公开原文网址"
                    placeholder="https:// … 公开原文完整网址"
                    value={url}
                    onChange={(e) => setUrl(e.target.value)}
                  />
                  <div className="flex items-end gap-2">
                    <label className="flex-1">
                      公开主题
                      <input
                        className={inputClass}
                        value={topic}
                        onChange={(e) => setTopic(e.target.value)}
                      />
                    </label>
                    <label>
                      发布日期
                      <input
                        type="date"
                        className={inputClass}
                        value={published}
                        onChange={(e) => setPublished(e.target.value)}
                      />
                    </label>
                    <label>
                      授权截止
                      <input
                        type="date"
                        className={inputClass}
                        value={expires}
                        onChange={(e) => setExpires(e.target.value)}
                      />
                    </label>
                    <PrimaryButton
                      disabled={
                        busy || !topic || !url || !published || !expires
                      }
                      onClick={() =>
                        void run(async () => {
                          await save(
                            "site",
                            { url, topic, published, expires },
                            "授权该原文",
                          );
                          setUrl("");
                          setTopic("");
                        })
                      }
                    >
                      授权原文
                    </PrimaryButton>
                  </div>
                </div>
                {siteList.map((s) => (
                  <div
                    key={s.id}
                    className="flex items-center gap-3 border-b pb-3"
                  >
                    <div className="min-w-0 flex-1">
                      <b>{s.topic}</b> · 有效至 {s.expires}
                      <p className="break-all text-xs">{s.url}</p>
                      <p className="text-xs text-slate-500">
                        {s.ready ? "已缓存" : "未取得原文"} {s.checked}
                      </p>
                    </div>
                    <SecondaryButton
                      disabled={busy}
                      onClick={() =>
                        void run(async () => {
                          try {
                            await refreshSite(s.id);
                          } finally {
                            await load();
                          }
                        })
                      }
                    >
                      读取原文
                    </SecondaryButton>
                    <SecondaryButton
                      disabled={busy}
                      onClick={() =>
                        void run(() =>
                          save("revoke", { site: s.id }, "撤销授权"),
                        )
                      }
                    >
                      撤销
                    </SecondaryButton>
                  </div>
                ))}
              </>
            )}
          </>
        )}
        {row && detail && (
          <>
            <div className="flex flex-wrap items-center gap-3">
              <Badge status={detail.status} />
              <span className="min-w-0 flex-1 break-all text-xs">
                {row.source || row.path}
              </span>
              <SecondaryButton
                disabled={busy}
                onClick={() => void run(() => check([row]))}
              >
                立即核对
              </SecondaryButton>
              <SecondaryButton
                disabled={busy}
                onClick={() =>
                  void run(() =>
                    save(
                      "authority",
                      { enable: !row.authority },
                      row.authority ? "取消权威依据" : "指定本版本为权威依据",
                    ),
                  )
                }
              >
                {row.authority ? "取消权威依据" : "设为权威依据"}
              </SecondaryButton>
            </div>
            {detail.fault && <p className="text-amber-800">{detail.fault}</p>}
            {!!detail.sources.length && (
              <details>
                <summary className="cursor-pointer">
                  核对监控来源（{detail.sources.length}）
                </summary>
                <p className="py-2 text-xs">
                  确认前请先检查并保留个人批注。原生导入文档在确认后允许后续同步更新。关联分篇只提醒变化。
                </p>
                {detail.sources.map((s) => (
                  <div key={s.id} className="flex items-center gap-2 py-2">
                    <p className="min-w-0 flex-1 break-all text-xs">{s.path}</p>
                    <SecondaryButton
                      disabled={busy}
                      onClick={() =>
                        void run(() =>
                          save(
                            "bind",
                            { record: s.id },
                            s.target === row.path
                              ? "允许原件更新当前版本"
                              : "关联并提醒变更",
                          ),
                        )
                      }
                    >
                      {s.target === row.path ? "确认同步来源" : "关联分篇"}
                    </SecondaryButton>
                  </div>
                ))}
              </details>
            )}
            {detail.lines.some(
              (l) =>
                l[1].includes("worksinan-asset://") &&
                l[1].toLowerCase().includes(".pdf"),
            ) && (
              <div className="flex flex-wrap items-center gap-2">
                <label>
                  起始页{" "}
                  <input
                    type="number"
                    min={1}
                    className="w-20 rounded border p-1"
                    value={startPage}
                    onChange={(e) => setStartPage(Number(e.target.value))}
                  />
                </label>
                <SecondaryButton
                  disabled={
                    busy || !Number.isInteger(startPage) || startPage < 1
                  }
                  onClick={() =>
                    void run(async () => {
                      if (
                        !(await confirm({
                          title: "补读原 PDF",
                          message:
                            "在本机识别第 " +
                            startPage +
                            " 页并追加到正文，需安装 pdftoppm 和 tesseract。",
                        }))
                      )
                        return;
                      await invoke("ocr_workspace_doc", {
                        relPath: row.path,
                        firstPage: startPage,
                        lastPage: startPage,
                      });
                      const next = await load();
                      const item = next.docs.find((d) => d.doc === row.doc);
                      if (item) await select(item);
                    })
                  }
                >
                  本机补读一页
                </SecondaryButton>
              </div>
            )}
            <div className="flex items-center gap-2">
              <input
                className={inputClass}
                value={query}
                placeholder="查找正文或行号"
                onChange={(e) => {
                  setQuery(e.target.value);
                  setLimit(60);
                }}
              />
              <select
                aria-label="比较历史版本"
                className={inputClass}
                disabled={busy}
                value={version ?? ""}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  setVersion(v);
                  setHistory("");
                  if (v)
                    void run(async () =>
                      setHistory(
                        await knowledge<string>("history", {
                          doc: row.doc,
                          version: v,
                        }),
                      ),
                    );
                }}
              >
                <option value="">仅看当前版本</option>
                {detail.history.slice(1).map((h) => (
                  <option key={h.id} value={h.id}>
                    对照版本 {h.id} · {h.created}
                  </option>
                ))}
              </select>
            </div>
            <div
              className={cn(
                "grid gap-3",
                version ? "grid-cols-2" : "grid-cols-1",
              )}
            >
              {!!version && (
                <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-all rounded-lg bg-slate-100 p-3 font-sans text-xs leading-6">
                  {history
                    .split("\n")
                    .map((s, i) => i + 1 + "  " + s)
                    .join("\n")}
                </pre>
              )}
              <div className="max-h-64 divide-y overflow-y-auto rounded-lg border">
                {filtered.slice(0, limit).map(([n, s, k]) => (
                  <button
                    key={n}
                    className={cn(
                      "flex w-full items-start gap-2 p-2 text-left text-xs",
                      line === n ? "bg-indigo-100" : "hover:bg-slate-50",
                    )}
                    onClick={() => {
                      setLine(n);
                      setNote("");
                    }}
                  >
                    <span className="min-w-7 text-slate-500">{n}</span>
                    <span className="flex-1 whitespace-pre-wrap break-all">
                      {s}
                    </span>
                    <Badge status={k} />
                  </button>
                ))}
                {filtered.length > limit && (
                  <SecondaryButton onClick={() => setLimit((n) => n + 60)}>
                    加载余下原文
                  </SecondaryButton>
                )}
              </div>
            </div>
            <div className="space-y-2 rounded-xl bg-slate-50 p-3">
              <div className="flex items-center justify-between">
                <b>{line ? "核对第 " + line + " 行" : "核对当前全文"}</b>
                <button
                  className="text-xs text-indigo-700"
                  onClick={() => {
                    setLine(0);
                    setNote("");
                  }}
                >
                  改为全文
                </button>
              </div>
              <textarea
                className={textareaClass}
                rows={2}
                placeholder="核实依据、适用期间、退回原因等"
                value={note}
                onChange={(e) => setNote(e.target.value)}
              />
              <div className="flex flex-wrap items-center gap-2">
                <label className="flex items-center gap-2 whitespace-nowrap text-xs">
                  有效至
                  <input
                    type="date"
                    className={inputClass}
                    value={expires}
                    onChange={(e) => setExpires(e.target.value)}
                  />
                </label>
                {(
                  [
                    ["pending", "退回待核"],
                    ["rejected", "标为失效"],
                    ["confirmed", "确认核实"],
                  ] as const
                ).map(([decision, label]) => {
                  const Button =
                    decision === "confirmed" ? PrimaryButton : SecondaryButton;
                  return (
                    <Button
                      key={decision}
                      disabled={busy || !note.trim()}
                      onClick={() =>
                        void run(() => save("review", { decision }, label))
                      }
                    >
                      {label}
                    </Button>
                  );
                })}
              </div>
            </div>
            <details>
              <summary className="cursor-pointer">
                最近核实记录（{detail.reviews.length}）
              </summary>
              {detail.reviews.map((r) => (
                <p className="mt-2 break-all text-xs" key={r.id}>
                  {r.created} · {r.actor} · 版本 {r.version} ·{" "}
                  {r.line ? "第 " + r.line + " 行" : "全文"} ·{" "}
                  {r.decision === "rejected"
                    ? "失效"
                    : r.decision === "pending"
                      ? "待核实"
                      : "核实"}{" "}
                  {r.note} {r.expires && " · 至 " + r.expires}
                </p>
              ))}
            </details>
          </>
        )}
      </div>
    </Modal>
  );
}
