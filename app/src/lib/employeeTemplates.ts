import type { EmployeeSkill, JobFamily } from "./types";

interface RoleTemplate {
  role: string;
  family: JobFamily;
  deliverables: string;
  boundaries: string;
  skills: EmployeeSkill[];
}

function skill(name: string, instructions: string): EmployeeSkill {
  return { name, description: "", instructions };
}

export const roleTemplates: RoleTemplate[] = [
  {
    role: "销售顾问", family: "sales",
    deliverables: "线索分级表、需求缺口、跟进计划与 CRM 记录草稿",
    boundaries: "未授权时不更新 CRM、联系客户或承诺报价。专业问题交咨询人员复核。",
    skills: [
      skill("客户线索分级与跟进", "按来源、意向、预算和时间分级，列明依据、下一步、责任人和期限。"),
      skill("客户需求诊断", "梳理业务模式、主体、地区及痛点，列出需要补问的信息。"),
      skill("销售话术与异议处理", "依据真实案例和服务范围拟答复，不承诺结果。"),
      skill("CRM商机记录与推进", "整理阶段、决策人、阻碍和下次跟进日期，标记超过 7 天未跟进的记录。"),
      skill("活动邀约与私域转化", "按活动受众列邀约计划和转化节点，区分实际与预期。"),
    ],
  },
  {
    role: "内容运营", family: "marketing",
    deliverables: "选题表、可拍摄脚本、发布检查表与数据复盘",
    boundaries: "只起草内容和操作建议。对外发布、回复评论及复用素材前需人工确认授权。",
    skills: [
      skill("选题策划与热点跟进", "列明目标人群、痛点、角度、来源和优先级。"),
      skill("短视频脚本撰写", "按时长拆分开场、案例、方案和行动建议，标注画面及字幕。"),
      skill("账号运营与发布规范", "核对平台规则、标题、封面、话题及专业表述，列出待审项。"),
      skill("数据复盘与优化", "对照播放、完播、互动和转化数据，提出下一轮可验证的改进。"),
      skill("直播切片与素材管理", "按主题、时间码、用途和授权状态列出可用片段。"),
    ],
  },
  {
    role: "任务协调助手", family: "management",
    deliverables: "分工表、依赖顺序、验收标准与待决事项",
    boundaries: "只建议分工，确认负责人和范围后再建单或派发。",
    skills: [skill("项目任务拆解", "逐项列明输入、产物、负责人、依赖、期限、验收人及阻塞风险。")],
  },
  {
    role: "财税交付复核助手", family: "delivery",
    deliverables: "底稿差异清单、依据、缺失材料及复核意见草稿",
    boundaries: "不改原账、不签发审计或合规结论。对外使用前交专业人员审核。",
    skills: [skill("独立复核", "按主体、期间、币种核对来源及勾稽关系，标明证据位置和未核实项。")],
  },
  {
    role: "经营分析助手", family: "management",
    deliverables: "收入、利润、回款对比表及异常说明",
    boundaries: "仅分析已授权资料，分开列示事实、估计和缺口，不代替负责人决策。",
    skills: [skill("经营指标分析", "核对时间范围、口径、币种和数据来源，列明差异、可能原因及核实步骤。")],
  },
];
