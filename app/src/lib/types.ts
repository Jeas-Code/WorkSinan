export type ToastTone = "success" | "error" | "info";

export type ThemeMode = "system" | "light" | "dark";

export type ThemeSkin =
  | "ocean"
  | "maple"
  | "rainforest"
  | "starry"
  | "desert"
  | "sakura"
  | "cyberpunk"
  | "snow_mountain"
  | "racing"
  | "spacex"
  | "classic";

export interface AppearanceConfig {
  skin: ThemeSkin;
  mode: ThemeMode;
  hasWallpaper: boolean;
  wallpaperBlur: number;
  wallpaperOverlay: number;
  glassOpacity: number;
  stageOpacity: number;
  sidebarOpacity: number;
}

export interface McpStatus {
  running: boolean;
  url: string;
  error?: string | null;
  startedAt?: string | null;
}

export interface ExternalMcpServerStatus {
  id: string;
  transport: string;
  enabled: boolean;
  connected: boolean;
  readonlySafe: boolean;
  toolCount: number;
  tools: string[];
  error?: string | null;
  lastSyncedAt?: string | null;
}

export interface SchedulerConfig {
  enabled: boolean;
  intervalSeconds: number;
  maxConcurrency: number;
  autoContextLimit?: number;
  defaultTimeoutSeconds?: number;
  autoExtractMeetingTodos?: boolean;
}

export interface McpConfig {
  host: string;
  port: number;
  webhookToken?: string | null;
}

export interface ToolInfo {
  key: string;
  name: string;
  mode: string;
  executable: string;
  contextFile: string;
  mcpEnabled: boolean;
  autoPaste?: boolean;
  autoSubmit?: boolean;
  autoPasteDelayMs?: number;
  mcpShortPrompt?: boolean;
  quotaType?: string | null;
}

export interface ImPushConfig {
  enabled: boolean;
  provider: "feishu" | "wecom" | "dingtalk" | "custom" | string;
  webhookUrl: string;
  secret?: string | null;
  publicCallbackUrl?: string | null;
  feishuVerificationToken?: string | null;
  feishuEncryptKey?: string | null;
  notifyOnClarification: boolean;
  notifyOnWaitingReview: boolean;
  notifyOnFailed: boolean;
}

export interface QuickCaptureConfig {
  enabled: boolean;
  shortcut: string;
  defaultTool?: string | null;
  hideOnBlur: boolean;
}

export interface UpdaterConfig {
  endpoint?: string | null;
  pubkey?: string | null;
  autoCheck: boolean;
}

export interface TunnelStatus {
  cloudflaredAvailable: boolean;
  cloudflaredVersion?: string | null;
  tailscaleAvailable: boolean;
  tailscaleDomain?: string | null;
  running: boolean;
  publicUrl?: string | null;
  localPort: number;
  message: string;
}

export interface AppUpdateCheck {
  configured: boolean;
  available: boolean;
  currentVersion: string;
  version?: string | null;
  pubDate?: string | null;
  notes?: string | null;
  endpoint?: string | null;
  message: string;
}

export interface KnowledgeCitation {
  version: number;
  location: string;
  line: number;
  index: number;
  docId: string;
  docType: string;
  title: string;
  relPath: string;
  tags: string;
  excerpt: string;
}

export interface KnowledgeQaResult {
  answer: string;
  mode: "cloud_llm" | "local_extract" | string;
  model?: string | null;
  citations: KnowledgeCitation[];
  searchedCount: number;
}

export interface GitSyncStatus {
  gitAvailable: boolean;
  isRepo: boolean;
  branch: string;
  remoteUrl: string;
  dirtyCount: number;
  changedFiles?: string[];
  hasConflict?: boolean;
  conflictFiles?: string[];
  recoveryRef?: string | null;
  message: string;
}

export interface GitSyncResult {
  branch: string;
  committed: boolean;
  pulled: boolean;
  pushed: boolean;
  recoveryRef?: string | null;
  message: string;
}

export interface SnapshotExportResult {
  path: string;
  fileCount: number;
  totalBytes: number;
  scope?: string;
  includesDatabase?: boolean;
  sanitizedFiles?: string[];
  excludedSecrets?: string[];
}

export interface SnapshotImportResult {
  restoredFiles: number;
  skippedSensitive?: string[];
}

export interface Bootstrap {
  workspaceRoot: string;
  outputsRoot: string;
  toolsYaml: string;
  scheduler: SchedulerConfig;
  mcp: McpConfig;
  imPush: ImPushConfig;
  quickCapture: QuickCaptureConfig;
  updater: UpdaterConfig;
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
  deduplicated?: number;
  extractedArchives?: number;
  targetDir: string;
  cancelled?: boolean;
}

export interface DuplicateDocItem {
  relPath: string;
  title: string;
  updatedAt: string;
  sizeBytes: number;
  keep: boolean;
}

export interface DuplicateGroup {
  key: string;
  reason: string;
  items: DuplicateDocItem[];
}

export interface DuplicateScanResult {
  totalScanned: number;
  groups: DuplicateGroup[];
  removableCount: number;
}

export interface DeduplicateResult {
  removedCount: number;
  removedPaths: string[];
  failed: ImportSkippedFile[];
}

export interface ImportProgress {
  jobId: string;
  stage: "scanning" | "extracting" | "importing" | "indexing" | "done" | "cancelled" | string;
  scannedEntries: number;
  total: number;
  processed: number;
  imported: number;
  skipped: number;
  currentFile: string;
  cancelled: boolean;
}

export interface WorkspaceAssetInfo {
  relPath: string;
  absPath: string;
  name: string;
  kind: "image" | "video" | "audio" | "archive" | "file" | string;
  mime: string;
  size: number;
  dataUrl?: string | null;
}

export type TaskStatus =
  | "todo"
  | "running"
  | "waiting_review"
  | "done"
  | "failed";

export interface TaskItem {
  scheduledAt?: string | null;
  projectId?: string | null;
  weakDependsOn?: string[];
  autonomyMode?: "smart" | "conservative" | "autonomous" | null;
  revision?: number;
  blocked?: string | null;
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
  /** 调度优先级：0 普通 / 1 高 / 2 紧急 */
  priority?: number;
  /** 前置依赖任务 ID 列表 */
  dependsOn?: string[];
  /** 自动验收门禁命令（例如 cargo test / npm test） */
  verifyCmd?: string | null;
  /** 验收通过后自动流转 done */
  autoApprove?: boolean;
  /** 最大自动重试次数 */
  maxRetries?: number;
  /** 已自动重试次数 */
  retryCount?: number;
  /** 审查打回已返工次数 */
  reworkCount?: number;
  /** 审查打回最大返工次数护栏 */
  maxReworks?: number;
  /** AI 通过 MCP 发起的人工澄清问题 */
  clarificationQuestion?: string | null;
  /** 用户对澄清问题的最新回复 */
  clarificationAnswer?: string | null;
  /** 指派的数字员工 ID */
  employeeId?: string | null;
  /** 由聊天群组发起时的来源群组 ID */
  sourceGroupId?: string | null;
  /** 由聊天群组发起时的来源消息 ID */
  sourceMessageId?: string | null;
  /** 所属长期目标 ID */
  goalId?: string | null;
  /** 所属目标里程碑 ID */
  milestoneId?: string | null;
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

export interface TaskGitDiff {
  isGitRepo: boolean;
  workDir: string;
  branch: string;
  statusShort: string;
  stat: string;
  diff: string;
  truncated: boolean;
  changedFiles: number;
  message?: string | null;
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
  scheduledAt?: string | null;
  todoLine?: number;
  projectId?: string | null;
  weakDependsOn?: string[];
  autonomyMode?: "smart" | "conservative" | "autonomous" | null;
  revision?: number;
  blocked?: string | null;
  title: string;
  description?: string;
  contextDocIds?: string[];
  assignedTool?: string | null;
  autoRun?: boolean;
  tags?: string[];
  workDir?: string | null;
  priority?: number;
  dependsOn?: string[];
  verifyCmd?: string | null;
  autoApprove?: boolean;
  maxRetries?: number;
  maxReworks?: number;
  employeeId?: string | null;
}

export type TaskExportFormat = "json" | "csv" | "markdown";

export interface TaskExportResult {
  path: string;
  format: TaskExportFormat | string;
  exportedCount: number;
}

export interface TaskImportOptions {
  skipDuplicates?: boolean;
  preserveStatus?: boolean;
}

export interface TaskImportSkipped {
  index: number;
  title: string;
  reason: string;
}

export interface TaskImportResult {
  format: string;
  total: number;
  imported: number;
  skipped: TaskImportSkipped[];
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

export interface MeetingActionDraft {
  title: string;
  description: string;
  priority: number;
  tags: string[];
}

export interface MeetingDistillResult {
  mode: "cloud_llm" | "rule_based" | string;
  summary: string;
  decisions: string[];
  risks: string[];
  actionItems: MeetingActionDraft[];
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

export interface LocalInterfaceInfo {
  name: string;
  ip: string;
  isTun: boolean;
  isLoopback: boolean;
}

export interface SystemProxyInfo {
  enabled: boolean;
  httpProxy?: string | null;
  httpsProxy?: string | null;
  socksProxy?: string | null;
  tunDetected: boolean;
  tunInterfaces: string[];
  summary: string;
}

export interface TrafficSummary {
  runningToolCount: number;
  activeConnectionCount: number;
  totalBytesIn: number;
  totalBytesOut: number;
  totalBytes: number;
  proxyConnectionCount: number;
  directConnectionCount: number;
  localConnectionCount: number;
  bytesAvailable: boolean;
}

export interface ToolTrafficSummary {
  toolKey: string;
  toolName: string;
  mode: string;
  pids: number[];
  processNames: string[];
  activeConnections: number;
  bytesIn: number;
  bytesOut: number;
  totalBytes: number;
  proxyConnections: number;
  directConnections: number;
  topSites: string[];
}

export type TrafficRouteType = "proxy" | "tun_proxy" | "direct" | "local" | string;

export interface TrafficLogEntry {
  id: string;
  recordedAt: string;
  toolKey: string;
  toolName: string;
  pid: number;
  processName: string;
  protocol: string;
  localIp: string;
  localPort: number;
  remoteIp: string;
  remotePort: number;
  remoteHost: string;
  serviceLabel?: string | null;
  routeType: TrafficRouteType;
  routeDetail: string;
  state: string;
  active: boolean;
  bytesIn: number;
  bytesOut: number;
  totalBytes: number;
  deltaBytes: number;
}

export interface TrafficOverview {
  sampledAt: string;
  localIps: LocalInterfaceInfo[];
  systemProxy: SystemProxyInfo;
  summary: TrafficSummary;
  tools: ToolTrafficSummary[];
  logs: TrafficLogEntry[];
}

export interface GatewayRoute {
  appKey: string;
  appName: string;
  upstreamUrl: string;
  providerName: string;
  defaultModel?: string | null;
  source: "default" | "cli_config" | "manual" | string;
  enabled: boolean;
  envVarHint: string;
}

export interface GatewayConfig {
  autoStart: boolean;
  host: string;
  port: number;
  scanLocalSessions: boolean;
  routes: GatewayRoute[];
}

export interface GatewayStatus {
  running: boolean;
  host: string;
  port: number;
  baseUrl: string;
  error?: string | null;
  startedAt?: string | null;
}

export type GatewayClientType = "cli" | "desktop" | "web" | string;

export interface GatewayRequestLog {
  id: string;
  recordedAt: string;
  source: "gateway" | "session_log" | "web_ingest" | string;
  clientType: GatewayClientType;
  appKey: string;
  appName: string;
  providerName: string;
  model: string;
  method: string;
  requestPath: string;
  upstreamHost: string;
  upstreamUrl: string;
  clientIp: string;
  routeType: TrafficRouteType;
  routeDetail: string;
  statusCode: number;
  stream: boolean;
  requestBytes: number;
  responseBytes: number;
  totalBytes: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
  costUsd?: number | null;
  ttftMs?: number | null;
  durationMs: number;
  tokensPerSec?: number | null;
  error?: string | null;
}

export interface LocalCliDetectedRoute {
  appKey: string;
  appName: string;
  providerName: string;
  upstreamUrl: string;
  defaultModel?: string | null;
  sourceFile: string;
}

export interface LocalDiscoverySummary {
  detectedRoutes: LocalCliDetectedRoute[];
  importedCount: number;
  sessionSources: string[];
  sessionLogCount: number;
}

export interface ActiveModelHint {
  appKey: string;
  appName: string;
  clientType: GatewayClientType;
  model: string;
  providerName: string;
  source: string;
  lastSeenAt: string;
}

export interface TrafficGatewayOverview {
  status: GatewayStatus;
  config: GatewayConfig;
  discovery: LocalDiscoverySummary;
  activeModels: ActiveModelHint[];
  logs: GatewayRequestLog[];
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

export interface TriggerItem {
  id: string;
  name: string;
  enabled: boolean;
  scheduleKind: "daily" | "weekly" | "interval" | string;
  scheduleValue: string;
  taskTitle: string;
  taskDescription: string;
  assignedTool?: string | null;
  workDir?: string | null;
  verifyCmd?: string | null;
  autoRun: boolean;
  autoApprove: boolean;
  maxRetries: number;
  priority: number;
  tags: string[];
  contextDocIds?: string[];
  playbookId?: string | null;
  employeeId?: string | null;
  lastRunAt?: string | null;
  nextRunAt?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface TriggerInput {
  name: string;
  enabled?: boolean;
  scheduleKind: "daily" | "weekly" | "interval";
  scheduleValue: string;
  taskTitle: string;
  taskDescription?: string;
  assignedTool?: string | null;
  workDir?: string | null;
  verifyCmd?: string | null;
  autoRun?: boolean;
  autoApprove?: boolean;
  maxRetries?: number;
  priority?: number;
  tags?: string[];
  contextDocIds?: string[];
  playbookId?: string | null;
  employeeId?: string | null;
}

export interface PlaybookInputVar {
  key: string;
  label: string;
  defaultValue?: string | null;
  required: boolean;
}

export interface PlaybookStep {
  title: string;
  role: string;
  promptTemplate?: string;
  autoApprove?: boolean;
  verifyCmd?: string | null;
  assignedTool?: string | null;
  employeeId?: string | null;
  checklist?: string[];
  antiPatterns?: string[];
}

export interface PlaybookItem {
  id: string;
  name: string;
  description: string;
  steps: PlaybookStep[];
  tags?: string[];
  custom?: boolean;
  inputVars?: PlaybookInputVar[];
  checklist?: string[];
  antiPatterns?: string[];
  sourceKind?: string | null;
  sourceRefs?: string[];
  runCount?: number;
  passCount?: number;
}

export interface SaveCustomPlaybookInput {
  id?: string | null;
  name: string;
  description?: string;
  steps: PlaybookStep[];
  tags?: string[];
  inputVars?: PlaybookInputVar[];
  checklist?: string[];
  antiPatterns?: string[];
  sourceKind?: string | null;
  sourceRefs?: string[];
}

export interface RunPlaybookInput {
  projectId?: string | null;
  playbookId: string;
  topic: string;
  workDir?: string | null;
  assignedTool?: string | null;
  verifyCmd?: string | null;
  autoRun?: boolean;
  variables?: Record<string, string> | null;
}

export type DistillSource =
  | { kind: "task"; task_id: string }
  | { kind: "pipeline_batch"; task_ids?: string[]; root_task_id?: string | null }
  | { kind: "chat_group"; group_id: string; limit_messages?: number | null };

export interface SopDistillRequest {
  source: DistillSource;
  hintName?: string | null;
  includeAntiPatterns?: boolean;
  includeVerifyCmd?: boolean;
}

export interface SopDistillDraft {
  name: string;
  description: string;
  tags: string[];
  inputVars: PlaybookInputVar[];
  steps: PlaybookStep[];
  checklist: string[];
  antiPatterns: string[];
  sourceKind: string;
  sourceRefs: string[];
  evidenceSummary: string;
  mode: "cloud_llm" | "heuristic_fallback" | string;
  tokensUsed: number;
}

export interface DigestTaskItem {
  id: string;
  title: string;
  status: string;
  summary: string;
  clarificationQuestion?: string | null;
  updatedAt: string;
}

export interface DigestQuotaAlert {
  toolKey: string;
  toolName: string;
  level: string;
  message: string;
}

export interface DigestGoalItem {
  planningPhase?: string;
  tokensUsedToday?: number;
  dailyTokenBudget?: number;
  id: string;
  title: string;
  status: string;
  groupId: string;
  groupName: string;
  ownerEmployeeId: string;
  ownerName: string;
  scheduleKind: string;
  scheduleValue: string;
  turnsUsedToday: number;
  dailyTurnBudget: number;
  totalTokenBudget?: number | null;
  totalTokensUsed?: number;
  totalTurnsUsed?: number;
  maxHops: number;
  currentState: string;
  lastHeartbeatAt?: string | null;
  nextHeartbeatAt?: string | null;
  needsHuman: boolean;
}

export interface DailyDigest {
  generatedAt: string;
  completed24h: DigestTaskItem[];
  waitingAction: DigestTaskItem[];
  failedCount: number;
  runningCount: number;
  todoCount: number;
  activeTriggers: number;
  nextTriggerAt?: string | null;
  quotaAlerts: DigestQuotaAlert[];
  activeGoals: number;
  goalsNeedingHuman: number;
  nextGoalHeartbeatAt?: string | null;
  goalHighlights: DigestGoalItem[];
}

export interface ProjectMemory {
  workDir: string;
  content: string;
  path: string;
}

export interface TaskBoardFilter {
  dateFrom?: string | null;
  dateTo?: string | null;
  status?: string | null;
  toolKey?: string | null;
  tag?: string | null;
  workDir?: string | null;
  employeeId?: string | null;
  source?: "all" | "workbench" | "chat" | string | null;
  priority?: number | null;
  keyword?: string | null;
}

export interface TaskBoardSummary {
  totalTasks: number;
  todoCount: number;
  runningCount: number;
  waitingReviewCount: number;
  doneCount: number;
  failedCount: number;
  completionRate: number;
  firstPassRate: number;
  autoRunRatio: number;
  totalRuns: number;
  totalExecSeconds: number;
  avgExecSeconds: number;
  avgLeadSeconds?: number | null;
  avgRunsPerDone: number;
  totalTokens: number;
  totalCostUsd: number;
}

export interface DimensionStat {
  key: string;
  label: string;
  taskCount: number;
  todoCount: number;
  runningCount: number;
  waitingReviewCount: number;
  doneCount: number;
  failedCount: number;
  runCount: number;
  totalExecSeconds: number;
  avgExecSeconds: number;
  completionRate: number;
}

export interface ToolDimensionStat extends DimensionStat {
  mode: string;
  totalTokens: number;
  totalCostUsd: number;
}

export interface DailyTrendPoint {
  date: string;
  createdCount: number;
  doneCount: number;
  execSeconds: number;
  runCount: number;
}

export interface TaskBoardTaskRow {
  id: string;
  title: string;
  status: TaskStatus;
  priority: number;
  assignedTool?: string | null;
  toolName: string;
  tags: string[];
  workDir?: string | null;
  autoRun: boolean;
  retryCount: number;
  runCount: number;
  execSeconds: number;
  leadSeconds?: number | null;
  totalTokens: number;
  costUsd: number;
  createdAt: string;
  updatedAt: string;
  reviewedAt?: string | null;
  employeeId?: string | null;
  employeeName?: string | null;
  sourceGroupId?: string | null;
}

export interface FilterOption {
  key: string;
  label: string;
  count: number;
}

export interface TaskBoardOptions {
  tools: FilterOption[];
  tags: FilterOption[];
  workDirs: FilterOption[];
  employees: FilterOption[];
}

export interface TaskBoardData {
  summary: TaskBoardSummary;
  byStatus: DimensionStat[];
  byTool: ToolDimensionStat[];
  byTag: DimensionStat[];
  byWorkDir: DimensionStat[];
  byEmployee: DimensionStat[];
  byPriority: DimensionStat[];
  dailyTrend: DailyTrendPoint[];
  tasks: TaskBoardTaskRow[];
  options: TaskBoardOptions;
}

export interface MemoryItem {
  id: string;
  scope: "user_profile" | "project" | "workflow" | "tool_routing" | string;
  scopeKey: string;
  category: string;
  content: string;
  evidenceRefs: string[];
  confidence: number;
  hitCount: number;
  status: "active" | "pending_confirm" | "archived" | string;
  createdAt: string;
  updatedAt: string;
  lastHitAt?: string | null;
}

export interface SaveMemoryInput {
  id?: string | null;
  scope: string;
  scopeKey?: string | null;
  category?: string | null;
  content: string;
  status?: string | null;
}

export interface InsightEvidence {
  kind: string;
  label: string;
  targetId: string;
}

export interface ProactiveInsight {
  id: string;
  kind: string;
  severity: "info" | "warn" | "high" | string;
  title: string;
  rationale: string;
  evidence: InsightEvidence[];
  actionType:
    | "create_task"
    | "create_trigger"
    | "create_playbook"
    | "evolve_employee"
    | "update_memory"
    | "none"
    | string;
  actionPayload: Record<string, unknown>;
  fingerprint: string;
  status: "new" | "accepted" | "dismissed" | "snoozed" | string;
  userFeedback?: string | null;
  createdAt: string;
  resolvedAt?: string | null;
}

export interface ReflectionRun {
  id: number;
  kind: string;
  cursorAt: string;
  tokensUsed: number;
  insightsCreated: number;
  memoriesUpdated: number;
  status: string;
  summary: string;
  createdAt: string;
}

export interface AdvisorScanResult {
  insightsCreated: number;
  activeInsights: number;
  pendingMemories: number;
  summary: string;
}

export interface ExecuteInsightResult {
  insight: ProactiveInsight;
  message: string;
  createdTaskId?: string | null;
}

export interface UserProfileMemory {
  content: string;
  path: string;
}

export interface ToolRecommendation {
  toolKey: string;
  toolName: string;
  score: number;
  passRate: number;
  avgExecSeconds: number;
  sampleCount: number;
  scopeLabel: string;
  reason: string;
}

export interface MemoryConsolidateResult {
  mergedCount: number;
  archivedStaleCount: number;
  activeRemaining: number;
}

export interface CloudLlmConfig {
  baseUrl: string;
  model: string;
  hasApiKey: boolean;
  embeddingModel: string;
  fastModel: string;
  reasoningModel: string;
  visionModel: string;
  configured: boolean;
}

export interface SaveCloudLlmInput {
  baseUrl: string;
  model: string;
  apiKey?: string | null;
  clearApiKey?: boolean;
  embeddingModel?: string | null;
  fastModel?: string | null;
  reasoningModel?: string | null;
  visionModel?: string | null;
}

export interface CloudLlmTestResult {
  ok: boolean;
  latencyMs: number;
  reply: string;
  model: string;
}

export interface CloudReflectionResult {
  insightsCreated: number;
  memoriesCreated: number;
  totalTokens: number;
  model: string;
  summary: string;
}

export interface EmbeddingIndexStatus {
  indexedDocs: number;
  totalDocs: number;
  model: string;
}

export interface EmbeddingSyncResult {
  newlyIndexed: number;
  skippedUnchanged: number;
  totalIndexed: number;
  totalDocs: number;
  model: string;
}

export type EmployeeRuntimeMode = "cli_agent" | "cloud_llm";
export type EmployeePermissionLevel = "readonly" | "workspace" | "full_local";

export interface EmployeeSkill {
  name: string;
  description: string;
  instructions: string;
}

export type JobFamily = "management" | "marketing" | "sales" | "delivery" | "engineering" | "support" | "other";

export interface EmployeeProfile {
  family: JobFamily | null;
  department: string;
  tags: string;
  pending: boolean | null;
  deliverables: string;
  boundaries: string;
}

export interface DigitalEmployee {
  profile?: EmployeeProfile;
  id: string;
  name: string;
  handle: string;
  role: string;
  avatarColor: string;
  bio: string;
  personaPrompt: string;
  skills: EmployeeSkill[];
  runtimeMode: EmployeeRuntimeMode | string;
  toolKey?: string | null;
  defaultWorkDir?: string | null;
  defaultVerifyCmd?: string | null;
  permissionLevel: EmployeePermissionLevel | string;
  allowedMcpTools: string[];
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface EmployeeInput {
  profile?: EmployeeProfile;
  name: string;
  handle: string;
  role?: string;
  avatarColor?: string;
  bio?: string;
  personaPrompt?: string;
  skills?: EmployeeSkill[];
  runtimeMode?: EmployeeRuntimeMode;
  toolKey?: string | null;
  defaultWorkDir?: string | null;
  defaultVerifyCmd?: string | null;
  permissionLevel?: EmployeePermissionLevel;
  allowedMcpTools?: string[];
  enabled?: boolean;
}

export interface ChatGroup {
  id: string;
  name: string;
  description: string;
  defaultWorkDir?: string | null;
  memberIds: string[];
  pinned: boolean;
  contextMessageLimit: number;
  createdAt: string;
  updatedAt: string;
}

export interface ChatGroupInput {
  name: string;
  description?: string;
  defaultWorkDir?: string | null;
  memberIds?: string[];
  pinned?: boolean;
  contextMessageLimit?: number;
}

export interface ChatToolCallLog {
  tool: string;
  summary: string;
  status: string;
}

export interface ChatTopic {
  id: string;
  groupId: string;
  projectId: string;
  projectName: string;
  name: string;
  archived: boolean;
  workDir: string | null;
  goalId?: string | null;
}

export interface ChatMessage {
  topicId?: string | null;
  id: string;
  groupId: string;
  senderType: "user" | "employee" | "system" | string;
  senderId: string;
  content: string;
  mentions: string[];
  replyToId?: string | null;
  linkedTaskIds: string[];
  toolCallsLog: ChatToolCallLog[];
  attachments?: Attachment[];
  status: "done" | "streaming" | "running" | "failed" | "cancelled" | string;
  createdAt: string;
  updatedAt: string;
}

export interface SendChatMessageResult {
  userMessage: ChatMessage;
  triggeredEmployeeIds: string[];
}

export type WatchFolderDocType = "knowledge" | "meeting" | "auto";

export interface WatchFolder {
  id: string;
  name: string;
  path: string;
  enabled: boolean;
  recursive: boolean;
  targetDocType: WatchFolderDocType | string;
  targetSubdir: string;
  autoTags: string[];
  extensions: string[];
  importExisting: boolean;
  lastSyncAt?: string | null;
  lastError?: string | null;
  importedCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface WatchFolderInput {
  name: string;
  path: string;
  enabled?: boolean;
  recursive?: boolean;
  targetDocType?: WatchFolderDocType;
  targetSubdir?: string;
  autoTags?: string[];
  extensions?: string[];
  importExisting?: boolean;
}

export interface WatchFolderRecord {
  id: number;
  folderId: string;
  sourcePath: string;
  fileSize: number;
  mtimeSecs: number;
  contentHash: string;
  targetRelPath?: string | null;
  status: "imported" | "updated" | "dedup_skipped" | "failed" | string;
  note: string;
  syncedAt: string;
}

export interface WatchScanResult {
  folderId: string;
  scanned: number;
  imported: number;
  updated: number;
  dedupSkipped: number;
  failed: number;
}

export interface DetectedWatchDir {
  kind: "wechat" | "feishu" | string;
  name: string;
  path: string;
  suggestedSubdir: string;
  suggestedTags: string[];
  hint: string;
}

export interface QuickChatAttachmentMeta {
  name: string;
  kind: "image" | "file" | string;
  path?: string | null;
}

export interface QuickChatSession {
  id: string;
  title: string;
  targetType: "tool" | "employee" | string;
  toolKey?: string | null;
  employeeId?: string | null;
  engineLabel: string;
  workDir?: string | null;
  enableWorkspaceMcp: boolean;
  messageCount: number;
  lastPreview: string;
  createdAt: string;
  updatedAt: string;
}

export interface QuickChatMessage {
  id: string;
  sessionId: string;
  role: "user" | "assistant" | string;
  content: string;
  engineLabel?: string | null;
  status: "streaming" | "done" | "error" | "aborted" | string;
  attachments: QuickChatAttachmentMeta[];
  toolCallsLog: ChatToolCallLog[];
  linkedTaskIds: string[];
  createdAt: string;
  updatedAt: string;
}

export interface QuickChatLaunchResult {
  sessionId: string;
  userMessageId: string;
  assistantMessageId: string;
  engineLabel: string;
}

export interface QuickChatSessionFilter {
  keyword?: string | null;
  toolKey?: string | null;
  employeeId?: string | null;
  datePrefix?: string | null;
  limit?: number | null;
}

export interface QuickChatSessionPatch {
  title?: string | null;
  targetType?: string | null;
  toolKey?: string | null;
  employeeId?: string | null;
  engineLabel?: string | null;
  workDir?: string | null;
  clearWorkDir?: boolean;
  enableWorkspaceMcp?: boolean;
}

export type GoalStatus = "active" | "paused" | "completed" | "archived";

export type GoalPlanningPhase =
  | "planning"
  | "awaiting_approval"
  | "executing"
  | "verifying"
  | "completed";

export interface Goal {
  projectId?: string | null;
  milestoneCount?: number;
  completedMilestones?: number;
  taskCount?: number;
  doneTasks?: number;
  id: string;
  title: string;
  description: string;
  successCriteria: string;
  status: GoalStatus | string;
  groupId: string;
  ownerEmployeeId: string;
  workDir?: string | null;
  scheduleKind: "daily" | "weekly" | "interval" | string;
  scheduleValue: string;
  maxHops: number;
  dailyTurnBudget: number;
  totalTokenBudget?: number | null;
  totalTokensUsed?: number;
  totalTurnsUsed?: number;
  turnsUsedToday: number;
  turnsDate: string;
  currentState: string;
  lastHeartbeatAt?: string | null;
  nextHeartbeatAt?: string | null;
  createdAt: string;
  updatedAt: string;
  planningPhase?: GoalPlanningPhase | string;
  dailyTokenBudget?: number;
  tokensUsedToday?: number;
  lastEventWakeupAt?: string | null;
  stallTimeoutMinutes?: number;
  lastStallAlertAt?: string | null;
  finalReportPath?: string | null;
}

export interface GoalSuggestion {
  groupId: string;
  ownerEmployeeId: string;
  eligible: string[];
  reviewers: string[];
  stages: GoalMilestoneInput[];
  signals: string[];
  samples: number;
  tokensPerCall: number;
  calls: number;
  totalTokenBudget: number;
}

export interface GoalInput {
  projectId?: string | null;
  title: string;
  description?: string;
  successCriteria?: string;
  status?: GoalStatus | string;
  groupId: string;
  ownerEmployeeId: string;
  workDir?: string | null;
  scheduleKind?: "daily" | "weekly" | "interval" | string;
  scheduleValue?: string;
  maxHops?: number;
  dailyTurnBudget?: number;
  totalTokenBudget?: number;
  currentState?: string;
  planningPhase?: GoalPlanningPhase | string;
  dailyTokenBudget?: number;
  stallTimeoutMinutes?: number;
}

export interface MilestoneBaselineArtifact {
  title: string;
  path: string;
  summary?: string;
}

export interface GoalMilestone {
  id: string;
  goalId: string;
  seq: number;
  title: string;
  description: string;
  acceptanceCriteria: string;
  verifyCmd?: string | null;
  status: "pending" | "in_progress" | "verifying" | "completed" | "blocked" | string;
  blockedReason?: string | null;
  completedAt?: string | null;
  createdAt: string;
  updatedAt: string;
  ownerEmployeeId?: string | null;
  reviewerEmployeeId?: string | null;
  requireReview?: boolean;
  reviewTaskId?: string | null;
  baselineArtifacts?: MilestoneBaselineArtifact[];
}

export interface GoalMilestoneInput {
  id?: string | null;
  seq?: number | null;
  title: string;
  description?: string;
  acceptanceCriteria?: string;
  verifyCmd?: string | null;
  status?: "pending" | "in_progress" | "verifying" | "completed" | "blocked" | string;
  blockedReason?: string | null;
  ownerEmployeeId?: string | null;
  reviewerEmployeeId?: string | null;
  requireReview?: boolean;
  baselineArtifacts?: MilestoneBaselineArtifact[];
}

export interface GoalEvent {
  id: string;
  goalId: string;
  eventType: string;
  sourceTaskId?: string | null;
  payloadJson: string;
  handled: boolean;
  createdAt: string;
  handledAt?: string | null;
}

export interface GoalFinalReport {
  goalId: string;
  reportPath: string;
  content: string;
}

export interface GoalDeliveries {
  milestones: GoalMilestone[];
  tasks: {
    id: string;
    title: string;
    milestoneId: string | null;
    outputDir: string;
    listing: ArtifactListing;
  }[];
  reportDir: string | null;
  report: string | null;
}

export interface GoalBoardDetail {
  oversight?: GoalOversight;
  draftVersion: string;
  goal: Goal;
  milestones: GoalMilestone[];
  tasks: TaskItem[];
  recentEvents: GoalEvent[];
  canonicalFacts?: CanonicalFact[];
  openConflicts?: ConflictTicket[];
  finalReportContent?: string | null;
}

export interface CanonicalFact {
  id: string;
  subjectKey: string;
  predicate: string;
  factValue: string;
  sourceDocId?: string | null;
  sourceRelPath: string;
  sourceQuote: string;
  version: number;
  status: "active" | "superseded" | string;
  approvedBy: string;
  workDir?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface ConflictTicket {
  id: string;
  subjectKey: string;
  existingFactId?: string | null;
  existingValue: string;
  candidateId: string;
  candidateValue: string;
  sourceRelPath: string;
  sourceQuote: string;
  severity: "info" | "warn" | "high" | string;
  status: "open" | "accepted_new" | "kept_old" | "dismissed" | string;
  resolutionNote?: string | null;
  resolvedBy?: string | null;
  createdAt: string;
  resolvedAt?: string | null;
}

export interface ResolveConflictResult {
  ticket: ConflictTicket;
  canonicalFact?: CanonicalFact | null;
}

export interface ReviewInboxSummary {
  openConflictCount: number;
  waitingReviewCount: number;
  activeFactCount: number;
}

export interface ObjectiveRule {
  kind: "delivery" | "metric" | "operation";
  title: string;
  milestoneId: string;
  filename: string;
  startDay: string;
  endDay: string | null;
  unit: string | null;
  target: number | null;
}
export interface GoalOversight {
  version: number;
  decisions: { id: string; version: number; reason: string; createdAt: string }[];
  assignments: { taskId: string; employeeId: string; reason: string; at: string }[];
  assessments: {
    id: string;
    rule: ObjectiveRule;
    status: "missing" | "met" | "operating" | "observing" | "missed";
    actual: number | null;
    verified: number;
    expected: number;
    late: number;
    files: { task: string; path: string; current: boolean; period: string | null; day: string | null }[];
  }[];
}
