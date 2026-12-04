export type ToastTone = "success" | "error" | "info";

export type ThemeMode = "system" | "light" | "dark";

export interface McpStatus {
  running: boolean;
  url: string;
  error?: string | null;
  startedAt?: string | null;
}

export interface SchedulerConfig {
  enabled: boolean;
  intervalSeconds: number;
  maxConcurrency: number;
}

export interface McpConfig {
  host: string;
  port: number;
}

export interface ToolInfo {
  key: string;
  name: string;
  mode: string;
  executable: string;
  contextFile: string;
  mcpEnabled: boolean;
  quotaType?: string | null;
}

export interface Bootstrap {
  workspaceRoot: string;
  outputsRoot: string;
  toolsYaml: string;
  scheduler: SchedulerConfig;
  mcp: McpConfig;
  tools: ToolInfo[];
  mcpStatus: McpStatus;
  appVersion: string;
}

export interface DocumentItem {
  id: string;
  docType: "knowledge" | "meeting";
  title: string;
  relPath: string;
  tags: string;
  summary: string;
  updatedAt: string;
}

/** 任务附件：图片 / 文档 / 任意文件，文件本体存放在工作区 data/attachments 下 */
export interface Attachment {
  id: string;
  name: string;
  relPath: string;
  size: number;
  kind: "image" | "text" | "binary" | string;
}

/** 提交给后端的附件：给路径（文件选择器）或给 base64（粘贴 / 拖拽） */
export interface AttachmentInput {
  name?: string;
  path?: string;
  dataBase64?: string;
}

export interface ImportSkippedFile {
  path: string;
  reason: string;
}

export interface ImportResult {
  scanned: number;
  imported: DocumentItem[];
  skipped: ImportSkippedFile[];
  targetDir: string;
}

export type TaskStatus =
  | "todo"
  | "running"
  | "waiting_review"
  | "done"
  | "failed";

export interface TaskItem {
  id: string;
  title: string;
  description: string;
  status: TaskStatus;
  assignedTool?: string | null;
  autoRun: boolean;
  contextDocIds: string[];
  /** 任务描述里上传的图片与附件 */
  attachments: Attachment[];
  /** 用户指定的本地工作目录，AI 可在其中检索资料 */
  workDir?: string | null;
  /** 任务分类标签，用于「按标签」分组展示 */
  tags: string[];
  outputDir?: string | null;
  progress: number;
  reviewNote?: string | null;
  reviewedAt?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface TaskStatusCounts {
  all: number;
  todo: number;
  running: number;
  waiting_review: number;
  /** 已完成（done），不含失败 */
  closed: number;
  /** 执行失败（failed），独立计数 */
  failed: number;
}

/** 按本地工作目录统计的任务数；path 为 null 表示未指定目录 */
export interface WorkDirCount {
  path: string | null;
  count: number;
}

export interface TaskPage {
  items: TaskItem[];
  /** 过滤后的总数，用于提示「还有 N 条未加载」 */
  total: number;
  limit: number;
  offset: number;
  /** 全量状态计数，不受关键词影响 */
  statusCounts: TaskStatusCounts;
  /** 全量工作目录分布，供按目录分类筛选 */
  workDirs: WorkDirCount[];
}

export interface TaskRun {
  id: number;
  taskId: string;
  toolKey?: string | null;
  mode?: string | null;
  pid?: number | null;
  exitCode?: number | null;
  logPath?: string | null;
  startedAt?: string | null;
  finishedAt?: string | null;
}

export interface ArtifactInfo {
  name: string;
  relPath: string;
  size: number;
  modifiedAt: string;
  kind: "markdown" | "text" | "image" | "binary" | string;
}

export interface ArtifactListing {
  items: ArtifactInfo[];
  /** 因层数/数量上限，目录里还有文件没被列出 */
  truncated: boolean;
  maxFiles: number;
  maxDepth: number;
}

export interface SchedulerSkip {
  taskId: string;
  title: string;
  reason: string;
}

export interface SchedulerStatus {
  enabled: boolean;
  lastPatrolAt?: string | null;
  scanned: number;
  dispatched: number;
  skipped: SchedulerSkip[];
  nextRunAt?: string | null;
}

export interface DocumentHit extends DocumentItem {
  snippet: string;
}

export interface DocumentVersion {
  id: number;
  relPath: string;
  createdAt: string;
  size: number;
  preview: string;
}

export interface NewTaskInput {
  title: string;
  description?: string;
  contextDocIds?: string[];
  assignedTool?: string | null;
  autoRun?: boolean;
  tags?: string[];
  workDir?: string | null;
}

export interface TagInfo {
  name: string;
  /** 挂在当前标签下的任务数 */
  taskCount: number;
}

export interface TodoItem {
  text: string;
  line: number;
}

export interface ToolQuota {
  key: string;
  name: string;
  mode: string;
  quotaType?: string | null;
  level: "ok" | "warn" | "exceeded" | string;
  ratio: number;
  message: string;
  calls5h: number;
  callsToday: number;
  callsMonth: number;
  inputTokensMonth: number;
  outputTokensMonth: number;
  costMonth: number;
  unknownLogsMonth: number;
  warnThreshold: number;
  usageAggregate: "last" | "sum" | string;
  /** 最近一条流水的记录时间，为空表示该工具还没有执行流水 */
  lastLogAt?: string | null;
}

export interface TrashItem {
  name: string;
  size: number;
  modifiedAt: string;
  isDir: boolean;
}

export interface ToolProbe {
  key: string;
  name: string;
  mode: string;
  executable: string;
  found: boolean;
  version?: string | null;
  path?: string | null;
  /** 实际唤起方式：app（应用包）/ cli（命令行）/ path（文件路径） */
  launcher?: "app" | "cli" | "path" | string | null;
}

export interface QuotaLog {
  id: number;
  toolKey: string;
  taskId?: string | null;
  inputTokens: number;
  outputTokens: number;
  estimatedCostUsd: number;
  requestCount: number;
  usageSource: string;
  recordedAt: string;
}

export interface McpClient {
  key: string;
  name: string;
  path: string;
  exists: boolean;
}

export interface McpSnippet {
  url: string;
  json: string;
  cli: string;
}

export interface TaskUpdatedEvent {
  taskId: string;
  status: string;
  progress: number;
}

export interface TaskLogEvent {
  taskId: string;
  line: string;
}
