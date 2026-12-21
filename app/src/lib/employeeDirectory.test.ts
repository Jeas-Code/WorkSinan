import { describe, expect, it } from "vitest";
import {
  describeEmployee, emptyProfile, matchesEmployee, mergeSkills, recommendEmployees, sameSkillPeers,
} from "./employeeDirectory";
import type { DigitalEmployee } from "./types";

function employee(role: string): DigitalEmployee {
  return {
    id: role, role, name: "助手", handle: "Agent", avatarColor: "", bio: "",
    enabled: true, createdAt: "", updatedAt: "", personaPrompt: "", skills: [],
    runtimeMode: "cli_agent", permissionLevel: "workspace", allowedMcpTools: [],
  };
}

describe("数字员工目录", () => {
  it.each([
    ["销售部负责人", "management"], ["合伙人 · 市场与增长负责人", "management"],
    ["越南业务组 · 海外市场与内容运营", "marketing"], ["越南业务组 · 本地业务负责人", "delivery"],
    ["销售部 · 销售顾问（客户开发）", "sales"], ["咨询部 · 跨境架构与合规顾问", "delivery"],
    ["AI技术组 · 知识库与智能助手研发", "engineering"], ["知识库与会议管家", "support"],
    ["代码审查与测试工程师", "engineering"], ["行政人事组 · HR/行政", "support"], ["", "other"],
  ])("%s → %s", (role, family) => {
    expect(describeEmployee(employee(role)).family).toBe(family);
  });

  it("手工资料优先，跨字段搜索不修改原岗", () => {
    const emp = employee("销售部 · 销售顾问（待确认）");
    expect(describeEmployee(emp)).toMatchObject({ pending: true, department: "销售部" });
    emp.profile = { ...emptyProfile, pending: false, family: "delivery", department: "交付中心", tags: "香港 ODI", deliverables: "底稿" };
    expect(describeEmployee(emp)).toMatchObject({ pending: false, family: "delivery", department: "交付中心" });
    expect(matchesEmployee(emp, "@agent odi 财税 底稿 交付中心")).toBe(true);
    expect(matchesEmployee(emp, "ODI 越南")).toBe(false);
    expect(emp.role).toContain("待确认");
  });

  it("推荐依据是相关技能，排除禁用、待确认和无匹配项", () => {
    const emp = employee("顾问");
    emp.skills = [{ name: "ODI与资金池", description: "境外投资", instructions: "" }];
    expect(matchesEmployee(emp, "境外投资")).toBe(true);
    const people = [{ ...emp, enabled: false }, { ...emp, role: "顾问（待确认）" }, emp];
    expect(recommendEmployees(people, "请核对 ODI 资金池")).toEqual([{ emp, hits: ["odi", "资金池"] }]);
    expect(recommendEmployees(people, "普通工作报告")).toEqual([]);
  });

  it("复用技能时保留同名个人 SOP 并隔离后续编辑", () => {
    const skill = { name: "核对", instructions: "个人流程", description: "" };
    const extra = { ...skill, name: "复核" };
    const merged = mergeSkills([skill], [{ ...skill, instructions: "模板" }, extra, extra]);
    expect(merged).toEqual([skill, extra]);
    expect(merged[1]).not.toBe(extra);
  });

  it("示例只辅助选人，明确交付物覆盖示例", () => {
    const emp = employee("咨询部 · 跨境架构与合规顾问");
    expect(matchesEmployee(emp, "备案材料")).toBe(true);
    expect(emp.profile).toBeUndefined();
    expect(recommendEmployees([emp], "备案材料")).toEqual([]);
    emp.profile = { ...emptyProfile, deliverables: "客户问卷" };
    expect(matchesEmployee(emp, "备案材料")).toBe(false);
    expect(matchesEmployee(emp, "客户问卷")).toBe(true);
  });

  it("仅比较完整技能名称集合，忽略顺序和空技能员工", () => {
    const one = { name: "选题", description: "", instructions: "甲" };
    const two = { ...one, name: "剪辑" };
    const peers = sameSkillPeers([
      { ...employee("A"), skills: [one, two] },
      { ...employee("B"), name: "乙", skills: [two, { ...one, instructions: "乙" }] },
      { ...employee("C"), skills: [one] },
      employee("D"), employee("E"),
    ]);
    expect(peers.size).toBe(2);
    expect(peers.get("A")).toEqual(["乙"]);
  });
});
