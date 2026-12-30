import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as directory } from "@tauri-apps/plugin-dialog";
import {
  Modal,
  PrimaryButton,
  SecondaryButton,
  textareaClass,
} from "../../components/ui";
import { useConfirm } from "../../lib/confirm";
import { canApprove } from "../../lib/knowledge";
import { errText } from "../../lib/utils";

type Receipt = {
  id: string;
  choice: string;
  created: string;
  limitations: string;
  followup?: string;
  files: Record<string, string>;
  revision: number;
};
type Snapshot = {
  revision: number;
  evidence: string;
  files: { path: string; size: number; digest: string }[];
  truncated: boolean;
  receipt?: Receipt;
};
const labels = ["待补材料和未核事项", "影响范围及风险", "允许用途与使用限制"];

export default function ConditionalDelivery({
  id,
  waiting,
  onChanged,
}: {
  id: string;
  waiting: boolean;
  onChanged: () => void;
}) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        type="button"
        className="rounded-md bg-amber-50 px-2 py-1 text-xs text-amber-900"
        onClick={() => setOpen(true)}
      >
        有条件交付
      </button>
      {open && (
        <Decision
          id={id}
          waiting={waiting}
          close={() => setOpen(false)}
          onChanged={onChanged}
        />
      )}
    </>
  );
}
function Decision({
  id,
  waiting,
  close,
  onChanged,
}: {
  id: string;
  waiting: boolean;
  close: () => void;
  onChanged: () => void;
}) {
  const [data, setData] = useState<Snapshot>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [choice, setChoice] = useState("");
  const [limits, setLimits] = useState(["", "", ""]);
  const [files, setFiles] = useState<Record<string, string>>({});
  const [proof, setProof] = useState("");
  const [message, setMessage] = useState("");
  const confirm = useConfirm();
  useEffect(() => {
    let live = true;
    invoke<Snapshot>("conditional_delivery", {
      id,
      action: "inspect",
      input: {},
    })
      .then((d) => {
        if (live) setData(d);
      })
      .catch((e) => {
        if (live) setError(errText(e));
      });
    return () => {
      live = false;
    };
  }, [id]);
  const r = data?.receipt;
  const act = async (action: "approve" | "settle" | "export") => {
    if (!data || busy) return;
    setBusy(true);
    setError("");
    setMessage("");
    try {
      const destination =
        action === "export"
          ? await directory({
              directory: true,
              multiple: false,
              title: "选择工作区外的目录",
            })
          : null;
      if (action === "export" && typeof destination !== "string") return;
      const limitations =
        action === "settle"
          ? proof
          : limits.map((v, i) => labels[i] + " · " + v.trim()).join("\n");
      const title =
        action === "export"
          ? "导出已批准版本"
          : action === "settle"
            ? "确认补证已复核"
            : choice === "wait"
              ? "批准交付，原任务等待补证"
              : "批准交付，完成任务并建立补证待办";
      if (
        !(await confirm({
          title,
          message:
            action === "export"
              ? r?.limitations + "\n\n" + destination
              : limitations +
                "\n\n" +
                (action === "approve"
                  ? Object.keys(files).join("\n")
                  : "不会替代知识核实或目标终验。"),
          confirmLabel: "确认",
        }))
      )
        return;
      const result = await invoke<{ package?: string }>(
        "conditional_delivery",
        {
          id,
          action,
          input: {
            revision: data.revision,
            evidence: data.evidence,
            id: r?.id,
            files,
            choice,
            limitations,
            destination,
          },
        },
      );
      if (action === "export") {
        setMessage("已导出至 " + destination + " / " + result.package);
        return;
      }
      close();
      onChanged();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      open
      title="有条件交付"
      description="仅批准选中的文件。未核实内容继续受限，导出包附使用限制清单。"
      onClose={() => {
        if (!busy) close();
      }}
      width="max-w-3xl"
      footer={
        <>
          <SecondaryButton disabled={busy} onClick={close}>
            关闭
          </SecondaryButton>
          {waiting && (
            <PrimaryButton
              disabled={busy || !canApprove(choice, limits, files)}
              onClick={() => void act("approve")}
            >
              核对并批准
            </PrimaryButton>
          )}
        </>
      }
    >
      <div className="space-y-4 text-sm text-slate-700">
        {error && (
          <p role="alert" className="break-all text-rose-700">
            {error}
          </p>
        )}
        {message && (
          <p role="status" className="break-all text-emerald-700">
            {message}
          </p>
        )}
        {!data && !error && "正在比对交付文件…"}
        {data && !waiting && !r && <p>此任务没有待补证的交付记录。</p>}
        {r && (
          <section className="space-y-2 rounded-xl bg-amber-50 p-4 text-amber-950">
            <b>
              已批准 · {r.created} ·{" "}
              {r.choice === "finish" ? "已建补证待办" : "原任务待补证"}
            </b>
            <p className="whitespace-pre-wrap break-all">{r.limitations}</p>
            <p className="break-all text-xs">
              {Object.keys(r.files).join(" · ")}
            </p>
            {r.followup && <p className="text-xs">补证待办 {r.followup}</p>}
            <SecondaryButton disabled={busy} onClick={() => void act("export")}>
              导出此版本及限制清单
            </SecondaryButton>
            <details>
              <summary className="cursor-pointer py-2">完成补证复核</summary>
              <textarea
                value={proof}
                onChange={(e) => setProof(e.target.value)}
                className={textareaClass}
                placeholder="补证记录、依据和核实结论"
              />
              <SecondaryButton
                disabled={busy || !proof.trim()}
                onClick={() => void act("settle")}
              >
                确认补证已完成
              </SecondaryButton>
            </details>
          </section>
        )}
        {data && waiting && (
          <>
            <fieldset className="space-y-2">
              <legend className="mb-2 font-medium">选择已检查的成果文件</legend>
              {!data.files.length && <p>未找到非空交付文件。</p>}
              {data.truncated && <p>文件过多，仅能批准清单内的文件。</p>}
              {data.files.map((f) => (
                <label key={f.path} className="flex gap-2">
                  <input
                    type="checkbox"
                    checked={!!files[f.path]}
                    onChange={(e) => {
                      const n = { ...files };
                      if (e.target.checked) n[f.path] = f.digest;
                      else delete n[f.path];
                      setFiles(n);
                    }}
                  />
                  <span className="flex-1 break-all">{f.path}</span>
                  <span className="text-xs">
                    {f.size.toLocaleString()} 字节
                  </span>
                </label>
              ))}
            </fieldset>
            {labels.map((label, i) => (
              <label className="block" key={label}>
                {label}
                <textarea
                  className={textareaClass}
                  rows={2}
                  value={limits[i]}
                  onChange={(e) =>
                    setLimits(
                      limits.map((v, j) => (i === j ? e.target.value : v)),
                    )
                  }
                />
              </label>
            ))}
            <fieldset className="space-y-2 border-t pt-3">
              <legend>本次如何跟进</legend>
              <label className="flex gap-2">
                <input
                  type="radio"
                  name="choice"
                  checked={choice === "finish"}
                  onChange={() => setChoice("finish")}
                />
                完成原任务，自动创建关联补证待办
              </label>
              <label className="flex gap-2">
                <input
                  type="radio"
                  name="choice"
                  checked={choice === "wait"}
                  onChange={() => setChoice("wait")}
                />
                保留原任务等待补证，强依赖继续等待
              </label>
            </fieldset>
          </>
        )}
      </div>
    </Modal>
  );
}
