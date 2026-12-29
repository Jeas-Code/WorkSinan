export interface Recovery {
  runId: number;
  revision: number;
  phase: string;
  files: number;
  fingerprint: number[];
  verify: boolean;
  disabled: string | null;
}

const phases: Record<string, string> = {
  executing: "上轮执行结果未确认",
  generated: "生成已结束",
  verifying: "验收命令未通过或回执不明",
  verified: "已收到验收通过回执",
  not_started: "上轮未启动或请求被拒绝",
};

export function recoveryDescription(plan: Recovery) {
  return phases[plan.phase] ?? "没有可靠的生成完成记录";
}

export function recoveryInput(id: string, revision: number, plan: Recovery, manual: boolean, confirmed: boolean) {
  if (!confirmed || revision !== plan.revision || (!manual && (plan.disabled || !plan.files))) return null;
  return {
    id, revision, runId: plan.runId, confirmed, fingerprint: plan.fingerprint,
    action: manual ? "manual" : plan.verify ? "verify" : "deliver",
  };
}
