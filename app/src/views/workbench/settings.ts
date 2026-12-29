export const settingSections = [
  { id: "appearance", label: "外观与主题", words: "背景 壁纸 皮肤 毛玻璃" },
  { id: "workspace", label: "工作区目录", words: "文件 存储 数据 路径" },
  { id: "watch", label: "监控目录", words: "自动导入 文件夹 watch" },
  { id: "sync", label: "备份与同步", words: "导出 恢复 Git ZIP" },
  { id: "trash", label: "回收站", words: "删除 恢复 清理" },
  { id: "window", label: "启动与窗口", words: "开机 自动启动" },
  { id: "capture", label: "悬浮助手", words: "快捷键 快记" },
  { id: "update", label: "检查更新", words: "升级 版本" },
  { id: "cloud", label: "云端模型", words: "LLM OpenAI API 向量" },
  { id: "desktop", label: "桌面自动化", words: "粘贴 提交" },
  { id: "push", label: "消息推送", words: "飞书 钉钉 IM 企微" },
  { id: "scheduler", label: "主动巡检", words: "调度 并发 自治" },
  { id: "trigger", label: "定时触发", words: "周期 任务" },
  { id: "tools", label: "工具注册表", words: "CLI YAML 工具配置" },
  { id: "mcp", label: "MCP 与 Webhook", words: "外部接入 服务" },
] as const;

export function matchingSections(term: string) {
  return settingSections.filter(s =>
    [s.label, s.words, s.id].join(" ").toLowerCase().includes(term.trim().toLowerCase()));
}
