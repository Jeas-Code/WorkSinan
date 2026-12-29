import { describe, expect, it } from "vitest";
import { recoveryDescription, recoveryInput, type Recovery } from "./recovery";

const plan: Recovery = {
  runId: 17, revision: 3, phase: "generated", files: 1,
  fingerprint: [10, 20], disabled: null, verify: false,
};

describe("恢复执行", () => {
  it("未确认、任务版本变化时均不发起恢复", () => {
    expect(recoveryInput("t", 3, plan, false, false)).toBeNull();
    expect(recoveryInput("t", 4, plan, true, true)).toBeNull();
  });
  it("缺少可靠检查点时仅能确认回到手动待办", () => {
    const uncertain = { ...plan, phase: "executing", disabled: "生成回执未知" };
    expect(recoveryInput("t", 3, uncertain, false, true)).toBeNull();
    expect(recoveryInput("t", 3, uncertain, true, true)?.action).toBe("manual");
    expect(recoveryDescription(uncertain)).toContain("未确认");
    expect(recoveryInput("t", 3, { ...plan, files: 0 }, false, true)).toBeNull();
  });
  it("复用原轮次核对文件，仅在需要时重新执行验收", () => {
    expect(recoveryInput("t", 3, plan, false, true)).toMatchObject({
      action: "deliver", runId: 17, fingerprint: [10, 20],
    });
    expect(recoveryInput("t", 3, { ...plan, verify: true }, false, true)?.action).toBe("verify");
  });
});
