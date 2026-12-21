import type { DigitalEmployee, EmployeeProfile, EmployeeSkill, JobFamily } from "./types";

export const families: Record<JobFamily, string> = {
  management: "经营管理与决策",
  marketing: "市场增长与内容",
  sales: "销售与客户发展",
  delivery: "财税咨询与业务交付",
  engineering: "技术研发与实施",
  support: "知识管理与组织支持",
  other: "其他 / 未分类",
};

export const familyKeys = Object.keys(families) as JobFamily[];

export const emptyProfile: EmployeeProfile = {
  family: null, department: "", tags: "", pending: null, deliverables: "", boundaries: "",
};

type DirectoryEntry = Pick<DigitalEmployee, "name" | "handle" | "role" | "bio" | "skills" | "profile">;

const rules: [JobFamily, RegExp][] = [
  ["management", /合伙人|销售(部|团队)?负责人|经营管理|经营分析|项目管理|任务协调|总经理/],
  ["engineering", /研发|开发工程|全栈|审查与测试|代码|技术实施|系统实施|软件开发|AI技术/i],
  ["marketing", /新媒体|内容运营|市场运营|市场增长|海外市场|直播|视频|脚本撰写|渠道运营/],
  ["sales", /销售|售前|商机|客户开发|客户拓展|客户成功/],
  ["delivery", /财税|财务|会计|跨境架构|咨询|审计|账务|做账|核算|交付|本地业务|清关|ODI/i],
  ["support", /资料官|知识库|人事|行政|会议|招聘|知识管理|归档|\bHR\b/i],
];

function inferFamily(text: string) {
  return rules.find(([, pattern]) => pattern.test(text))?.[0];
}

// 示例只用于目录和选人，不能作为已验证的实际交付能力写回员工配置。
const examples: Partial<Record<JobFamily, [RegExp, string][]>> = {
  management: [
    [/销售/, "销售漏斗、逾期商机与团队跟进计划"],
    [/增长|市场/, "增长策略、渠道预算与复盘建议"],
    [/交付/, "交付标准、项目风险与升级建议"],
  ],
  marketing: [
    [/剪辑/, "剪辑时间码、字幕及素材授权检查表"],
    [/海外市场/, "本地化直播方案与获客复盘"],
    [/市场运营/, "渠道计划、线索来源与移交清单"],
    [/新媒体|账号运营/, "选题表、短视频脚本与发布检查表"],
  ],
  sales: [
    [/调研/, "竞品对比表与售前问答"],
    [/客户开发/, "客户画像、渠道名单与触达计划"],
    [/销售/, "线索分级、需求缺口与跟进草稿"],
  ],
  delivery: [
    [/架构|ODI/i, "跨境架构比较、备案材料和待核实事项"],
    [/核算与准则/, "核算依据、处理方案与核对表"],
    [/分级|审计流程/, "客户风险分级与审计流程建议"],
    [/底稿/, "做账模板与底稿缺口清单"],
    [/内部账务/, "客户交付清单与内部往来台账，分开核对"],
    [/本地业务/, "本地交付计划与清关材料清单"],
    [/财税顾问/, "客户需求诊断与咨询答复草稿"],
  ],
  engineering: [
    [/审查|测试/, "分级问题、验证记录与回归建议"],
    [/实施/, "实施检查表与培训手册"],
    [/知识库/, "知识检索设计与助手验收用例"],
    [/财税|财规/, "核算规则映射与产品测试用例"],
    [/开发|全栈/, "代码变更、单元测试与验证记录"],
  ],
  support: [
    [/人事|行政/, "招聘计划、制度草案与活动方案"],
    [/知识库|会议/, "带来源的纪要、行动项与知识索引"],
  ],
};

export function sameSkillPeers(employees: DigitalEmployee[]) {
  const groups = new Map<string, DigitalEmployee[]>();
  const peers = new Map<string, string[]>();
  for (const emp of employees) {
    if (!emp.skills.length) continue;
    const key = JSON.stringify(emp.skills.map(s => s.name.trim().toLowerCase()).sort());
    const group = groups.get(key) ?? [];
    group.push(emp);
    groups.set(key, group);
  }
  for (const group of groups.values()) {
    if (group.length < 2) continue;
    for (const emp of group) {
      peers.set(emp.id, group.filter(other => emp.id !== other.id).map(other => other.name));
    }
  }
  return peers;
}

export function describeEmployee(emp: DirectoryEntry) {
  const { role, profile } = emp;
  const parts = role.split(/\s*·\s*/);
  const org = parts.length > 1 && /(?:组|部|中心|团队)$/.test(parts[0]) ? parts[0] : "";
  const position = (org ? parts.slice(1).join(" · ") : role)
    .replace(/[（(]待确认[）)]|[，,]\s*待确认/g, "").trim();
  const family = profile?.family ?? inferFamily(role) ??
    inferFamily(emp.skills.map(s => s.name).join(" ")) ?? "other";
  const pending = profile?.pending ?? /待确认|分工待补充/.test(role + emp.bio);
  const department = profile?.department.trim() || org || role.match(/^(.+部)负责人$/)?.[1] || "";
  const example = profile?.deliverables ? undefined : examples[family]?.find(([pattern]) => pattern.test(role))?.[1];
  return { family, department, pending, position: position || "通用数字助手", example };
}

export function employeeSummary(emp: DirectoryEntry) {
  const { family, pending, position, example } = describeEmployee(emp);
  const output = example ? "示例 " + example : emp.profile?.deliverables;
  return [pending && "待确认", position, families[family], output].filter(Boolean).join(" · ");
}

export function matchesEmployee(emp: DirectoryEntry, query: string) {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const { family, department, pending, example, position } = describeEmployee(emp);
  const corpus = [emp.name, "@" + emp.handle, position, emp.bio, families[family], department, example,
    pending && "待确认", emp.profile?.tags, emp.profile?.deliverables,
    ...emp.skills.flatMap(s => [s.name, s.description])].filter(Boolean).join(" ").toLowerCase();
  return words.every(word => corpus.includes(word));
}

const generic = /^(负责|顾问|工程|人员|协助|工作|员工|处理|管理|高级|团队|分析|整理|报告|方案|服务|业务|负责人|工程师|完成|提供|执行)$/;

// 保留连续匹配的完整词组，避免把“资金池”拆成两个推荐理由。
function matchedTerms(query: string, text: string) {
  const hits = new Set<string>();
  for (const term of text.toLowerCase().match(/[a-z0-9]{2,}|[\u4e00-\u9fff]{2,}/g) ?? []) {
    if (/^[a-z0-9]/.test(term)) {
      if (query.includes(term)) hits.add(term);
      continue;
    }
    for (let i = 0; i < term.length - 1; i++) {
      let end = i + 2;
      if (!query.includes(term.slice(i, end))) continue;
      while (end < term.length && end - i < 12 && query.includes(term.slice(i, end + 1))) end++;
      const word = term.slice(i, end);
      if (!generic.test(word)) hits.add(word);
      i = end - 1;
    }
  }
  return [...hits].sort((a, b) => b.length - a.length)
    .filter((hit, index, all) => !all.slice(0, index).some(other => other.includes(hit)));
}

export function recommendEmployees(employees: DigitalEmployee[], task: string) {
  const query = task.trim().slice(0, 2000).toLowerCase();
  if (query.length < 2) return [];
  return employees.flatMap(emp => {
    if (!emp.enabled || describeEmployee(emp).pending) return [];
    const terms = [emp.role, emp.profile?.tags, emp.profile?.deliverables, ...emp.skills.map(s => s.name)];
    const hits = matchedTerms(query, terms.join(" "));
    return hits.length ? [{ emp, hits }] : [];
  }).sort((a, b) => b.hits.join("").length - a.hits.join("").length).slice(0, 3);
}

export function mergeSkills(current: EmployeeSkill[], incoming: EmployeeSkill[]) {
  const names = new Set(current.map(s => s.name.trim().toLowerCase()));
  const merged = [...current];
  for (const skill of incoming) {
    const name = skill.name.trim().toLowerCase();
    if (!name || names.has(name)) continue;
    names.add(name);
    merged.push({ ...skill });
  }
  return merged;
}
