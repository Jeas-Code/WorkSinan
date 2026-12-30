import { invoke } from "@tauri-apps/api/core";
import type {
  ObjectiveRule,
  AdvisorScanResult,
  AppearanceConfig,
  AppUpdateCheck,
  ArtifactListing,
  AttachmentInput,
  Bootstrap,
  CanonicalFact,
  ConflictTicket,
  KnowledgeQaResult,
  QuickCaptureConfig,
  QuickChatLaunchResult,
  QuickChatMessage,
  QuickChatSession,
  QuickChatSessionFilter,
  QuickChatSessionPatch,
  TunnelStatus,
  UpdaterConfig,
  ChatGroup,
  ChatGroupInput,
  ChatMessage,
  ChatTopic,
  CloudLlmConfig,
  CloudLlmTestResult,
  CloudReflectionResult,
  DailyDigest,
  DeduplicateResult,
  DigitalEmployee,
  DocumentHit,
  EmployeeInput,
  DocumentItem,
  DocumentVersion,
  DuplicateScanResult,
  EmbeddingIndexStatus,
  EmbeddingSyncResult,
  ExecuteInsightResult,
  ExternalMcpServerStatus,
  GitSyncResult,
  GitSyncStatus,
  Goal,
  GoalBoardDetail,
  GoalDeliveries,
  GoalFinalReport,
  GoalInput,
  GoalSuggestion,
  GoalMilestone,
  GoalMilestoneInput,
  MilestoneBaselineArtifact,
  ImPushConfig,
  ImportResult,
  McpClient,
  McpSnippet,
  McpStatus,
  MemoryConsolidateResult,
  MemoryItem,
  NewTaskInput,
  PlaybookItem,
  ProactiveInsight,
  ProjectMemory,
  QuotaLog,
  ReflectionRun,
  RunPlaybookInput,
  SaveCloudLlmInput,
  SaveCustomPlaybookInput,
  SaveMemoryInput,
  SchedulerStatus,
  SendChatMessageResult,
  SnapshotExportResult,
  SnapshotImportResult,
  SopDistillDraft,
  SopDistillRequest,
  TagInfo,
  TaskBoardData,
  TaskBoardFilter,
  TaskExportFormat,
  TaskExportResult,
  TaskImportOptions,
  TaskImportResult,
  TaskGitDiff,
  TaskItem,
  TaskPage,
  TaskRun,
  ToolProbe,
  ToolQuota,
  ToolRecommendation,
  GatewayConfig,
  TrafficGatewayOverview,
  TrafficOverview,
  MeetingDistillResult,
  TodoItem,
  TrashItem,
  DetectedWatchDir,
  TriggerInput,
  TriggerItem,
  UserProfileMemory,
  WatchFolder,
  WatchFolderInput,
  WatchFolderRecord,
  WatchScanResult,
  WorkspaceAssetInfo,
} from "./types";

export interface TaskQuery {
  keyword?: string;
  status?: string;
  workDir?: string;
  limit?: number;
  offset?: number;
}

export const api = {
  getBootstrap: () => invoke<Bootstrap>("get_bootstrap"),
  getAppAppearance: () => invoke<AppearanceConfig>("get_app_appearance"),
  syncAppAppearance: (appearance: AppearanceConfig) =>
    invoke<AppearanceConfig>("sync_app_appearance", { appearance }),
  openWorkspaceDir: () => invoke<void>("open_workspace_dir"),
  openOutputDir: (path: string) => invoke<void>("open_output_dir", { path }),
  openDocument: (relPath: string) => invoke<void>("open_document", { relPath }),

  listDocuments: (docType?: string) =>
    invoke<DocumentItem[]>("list_documents", { docType: docType ?? null }),
  readDocumentContent: (relPath: string) =>
    invoke<string>("read_document_content", { relPath }),
  createDocument: (docType: string, title: string, tags: string[]) =>
    invoke<DocumentItem>("create_document", { docType, title, tags }),
  saveDocument: (relPath: string, content: string) =>
    invoke<DocumentItem>("save_document", { relPath, content }),
  renameDocument: (relPath: string, title: string) =>
    invoke<DocumentItem>("rename_document", { relPath, title }),
  updateDocumentTags: (relPath: string, tags: string[]) =>
    invoke<DocumentItem>("update_document_tags", { relPath, tags }),
  listDocumentVersions: (relPath: string) =>
    invoke<DocumentVersion[]>("list_document_versions", { relPath }),
  /** 批量导入本地文件 / 目录到知识库或会议中心 */
  importDocuments: (
    docType: "knowledge" | "meeting",
    paths: string[],
    tags: string[] = [],
    jobId?: string,
  ) =>
    invoke<ImportResult>("import_documents", {
      docType,
      paths,
      tags,
      jobId: jobId ?? null,
    }),
  cancelImport: (jobId: string) => invoke<boolean>("cancel_import", { jobId }),
  scanDuplicateDocuments: (docType: "knowledge" | "meeting") =>
    invoke<DuplicateScanResult>("scan_duplicate_documents", { docType }),
  deduplicateDocuments: (docType: "knowledge" | "meeting", relPaths: string[]) =>
    invoke<DeduplicateResult>("deduplicate_documents", { docType, relPaths }),
  extractArchiveDocument: (relPath: string, removeArchiveDoc = false) =>
    invoke<ImportResult>("extract_archive_document", { relPath, removeArchiveDoc }),
  readWorkspaceAsset: (relPath: string) =>
    invoke<WorkspaceAssetInfo>("read_workspace_asset", { relPath }),
  openWorkspaceAsset: (relPath: string) =>
    invoke<void>("open_workspace_asset", { relPath }),
  saveDocPastedAsset: (docType: "knowledge" | "meeting", input: AttachmentInput) =>
    invoke<string>("save_doc_pasted_asset", { docType, input }),
  ocrWorkspaceDoc: (relPath: string) =>
    invoke<DocumentItem>("ocr_workspace_doc", { relPath }),
  readDocumentVersion: (versionId: number) =>
    invoke<string>("read_document_version", { versionId }),
  restoreDocumentVersion: (relPath: string, versionId: number) =>
    invoke<DocumentItem>("restore_document_version", { relPath, versionId }),
  deleteDocument: (relPath: string) =>
    invoke<void>("delete_document", { relPath }),
  rescanDocuments: () => invoke<DocumentItem[]>("rescan_documents"),
  extractTodos: (relPath: string, selectedText?: string) =>
    invoke<TodoItem[]>("extract_todos", {
      relPath,
      selectedText: selectedText ?? null,
    }),

  tasksById: (ids:string[]) => invoke<TaskItem[]>("tasks_by_id", {ids}),
  waiveAndRun: (task: TaskItem,reason:string,dependencies:[string,number][]) =>
    invoke<void>("waive_and_run",{id:task.id,revision:task.revision,reason,dependencies,toolKey:task.assignedTool}),
  listTasks: (query: TaskQuery = {}) =>
    invoke<TaskPage>("list_tasks", {
      limit: query.limit ?? null,
      offset: query.offset ?? null,
      keyword: query.keyword ?? null,
      status: query.status ?? null,
      workDir: query.workDir ?? null,
    }),
  createTask: (input: NewTaskInput) => invoke<TaskItem>("create_task", { input }),
  createTasksFromTodos: (inputs: NewTaskInput[]) =>
    invoke<TaskItem[]>("create_tasks_from_todos", { inputs }),
  exportTasks: (params: {
    path: string;
    format: TaskExportFormat;
    keyword?: string;
    status?: string;
    workDir?: string;
  }) =>
    invoke<TaskExportResult>("export_tasks", {
      path: params.path,
      format: params.format,
      keyword: params.keyword ?? null,
      status: params.status ?? null,
      workDir: params.workDir ?? null,
    }),
  importTasks: (path: string, options?: TaskImportOptions) =>
    invoke<TaskImportResult>("import_tasks", {
      path,
      options: options ?? null,
    }),
  updateTask: (id: string, input: NewTaskInput) =>
    invoke<TaskItem>("update_task", { id, input }),
  /** 追加任务附件（图片 / 文件），返回带最新附件清单的任务 */
  saveTaskAttachments: (id: string, files: AttachmentInput[]) =>
    invoke<TaskItem>("save_task_attachments", { id, files }),
  deleteTaskAttachment: (id: string, attachmentId: string) =>
    invoke<TaskItem>("delete_task_attachment", { id, attachmentId }),
  readTaskAttachment: (id: string, attachmentId: string) =>
    invoke<string>("read_task_attachment", { id, attachmentId }),
  /** 把附件文件写进系统剪贴板，可直接粘进 CLI / AI 客户端 */
  copyTaskAttachments: (id: string) => invoke<number>("copy_task_attachments", { id }),
  reviewTask: (
    id: string,
    approved: boolean,
    note?: string,
    archiveToKnowledge?: boolean,
    revision?: number,
  ) =>
    invoke<string|null>("review_task", {
      revision,
      id,
      approved,
      note: note ?? null,
      archiveToKnowledge: archiveToKnowledge ?? null,
    }),
  archiveTaskToKnowledge: (id: string) =>
    invoke<DocumentItem>("archive_task_to_knowledge", { id }),
  listTaskRuns: (id: string) => invoke<TaskRun[]>("list_task_runs", { id }),
  listTags: () => invoke<TagInfo[]>("list_tags"),
  createTag: (name: string) => invoke<TagInfo>("create_tag", { name }),
  deleteTag: (name: string) => invoke<number>("delete_tag", { name }),
  listTaskArtifacts: (id: string) =>
    invoke<ArtifactListing>("list_task_artifacts", { id }),
  readTaskArtifact: (id: string, relPath: string) =>
    invoke<string>("read_task_artifact", { id, relPath }),
  searchDocuments: (keyword: string, docType?: string) =>
    invoke<DocumentHit[]>("search_documents", {
      keyword,
      docType: docType ?? null,
    }),
  distillMeetingDocument: (relPath: string) =>
    invoke<MeetingDistillResult>("distill_meeting_document", { relPath }),
  getSchedulerStatus: () => invoke<SchedulerStatus>("get_scheduler_status"),
  listTrash: () => invoke<TrashItem[]>("list_trash"),
  restoreTrashItem: (name: string) =>
    invoke<string>("restore_trash_item", { name }),
  emptyTrash: () => invoke<number>("empty_trash"),
  openTrashDir: () => invoke<void>("open_trash_dir"),
  deleteTask: (id: string) => invoke<void>("delete_task", { id }),
  dispatchTask: (id: string, toolKey?: string | null) =>
    invoke<void>("dispatch_task", { id, toolKey: toolKey ?? null }),
  rerunTask: (id: string, toolKey?: string | null) =>
    invoke<void>("rerun_task", { id, toolKey: toolKey ?? null }),
  abortTask: (id: string) => invoke<void>("abort_task", { id }),
  completeDesktopTask: (id: string, summary?: string) =>
    invoke<void>("complete_desktop_task", { id, summary: summary ?? null }),
  getTaskLog: (id: string) => invoke<string>("get_task_log", { id }),
  getTaskGitDiff: (id: string) => invoke<TaskGitDiff>("get_task_git_diff", { id }),

  getQuotaOverview: () => invoke<ToolQuota[]>("get_quota_overview"),
  resetQuota: (toolKey?: string | null) =>
    invoke<ToolQuota[]>("reset_quota", { toolKey: toolKey ?? null }),
  listQuotaLogs: (limit?: number) =>
    invoke<QuotaLog[]>("list_quota_logs", { limit: limit ?? null }),
  adjustQuotaUsage: (
    toolKey: string,
    inputTokens: number,
    outputTokens: number,
    costUsd: number,
  ) =>
    invoke<ToolQuota[]>("adjust_quota_usage", {
      toolKey,
      inputTokens,
      outputTokens,
      costUsd,
    }),
  probeTools: () => invoke<ToolProbe[]>("probe_tools"),
  getTrafficMonitor: () => invoke<TrafficOverview>("get_traffic_monitor"),
  clearTrafficLogs: () => invoke<void>("clear_traffic_logs"),
  getTrafficGatewayOverview: () =>
    invoke<TrafficGatewayOverview>("get_traffic_gateway_overview"),
  saveTrafficGatewayConfig: (config: GatewayConfig) =>
    invoke<TrafficGatewayOverview>("save_traffic_gateway_config", { config }),
  startTrafficGateway: () =>
    invoke<TrafficGatewayOverview>("start_traffic_gateway"),
  stopTrafficGateway: () =>
    invoke<TrafficGatewayOverview>("stop_traffic_gateway"),
  scanLocalCliConfigs: () =>
    invoke<TrafficGatewayOverview>("scan_local_cli_configs"),
  clearGatewayLogs: () =>
    invoke<TrafficGatewayOverview>("clear_gateway_logs"),

  getToolsYaml: () => invoke<string>("get_tools_yaml"),
  saveToolsYaml: (text: string) =>
    invoke<Bootstrap>("save_tools_yaml_text", { text }),
  updateScheduler: (
    enabled: boolean,
    intervalSeconds: number,
    maxConcurrency: number,
    options?: {
      autoContextLimit?: number;
      defaultTimeoutSeconds?: number;
      autoExtractMeetingTodos?: boolean;
    },
  ) =>
    invoke<Bootstrap>("update_scheduler_settings", {
      enabled,
      intervalSeconds,
      maxConcurrency,
      autoContextLimit: options?.autoContextLimit ?? null,
      defaultTimeoutSeconds: options?.defaultTimeoutSeconds ?? null,
      autoExtractMeetingTodos: options?.autoExtractMeetingTodos ?? null,
    }),
  updateDesktopToolAutomation: (
    toolKey: string,
    autoPaste: boolean,
    autoSubmit: boolean,
    autoPasteDelayMs: number,
    mcpShortPrompt: boolean,
  ) =>
    invoke<Bootstrap>("update_desktop_tool_automation", {
      toolKey,
      autoPaste,
      autoSubmit,
      autoPasteDelayMs,
      mcpShortPrompt,
    }),
  saveImPushConfig: (imPush: ImPushConfig) =>
    invoke<Bootstrap>("save_im_push_config", { imPush }),
  testImPush: (imPush?: ImPushConfig | null) =>
    invoke<void>("test_im_push", { imPush: imPush ?? null }),
  getWorkspaceSyncStatus: () =>
    invoke<GitSyncStatus>("get_workspace_sync_status"),
  runWorkspaceGitSync: (remoteUrl?: string | null, commitMessage?: string | null) =>
    invoke<GitSyncResult>("run_workspace_git_sync", {
      remoteUrl: remoteUrl ?? null,
      commitMessage: commitMessage ?? null,
    }),
  exportWorkspaceSnapshot: (destPath: string) =>
    invoke<SnapshotExportResult>("export_workspace_snapshot", { destPath }),
  importWorkspaceSnapshot: (srcPath: string) =>
    invoke<SnapshotImportResult>("import_workspace_snapshot", { srcPath }),
  setWorkspace: (path: string) => invoke<Bootstrap>("set_workspace", { path }),
  getAutostart: () => invoke<boolean>("get_autostart_enabled"),
  setAutostart: (enabled: boolean) =>
    invoke<boolean>("set_autostart_enabled", { enabled }),

  getMcpStatus: () => invoke<McpStatus>("get_mcp_status"),
  restartMcp: () => invoke<McpStatus>("restart_mcp_server"),
  getExternalMcpStatus: () =>
    invoke<ExternalMcpServerStatus[]>("get_external_mcp_status"),
  reloadExternalMcpServers: () =>
    invoke<ExternalMcpServerStatus[]>("reload_external_mcp_servers"),
  getMcpSnippet: () => invoke<McpSnippet>("mcp_config_snippet"),
  detectMcpClients: () => invoke<McpClient[]>("detect_mcp_clients"),
  writeMcpConfig: (path: string) =>
    invoke<string>("write_mcp_config_file", { path }),

  listTriggers: () => invoke<TriggerItem[]>("list_triggers"),
  createTrigger: (input: TriggerInput) => invoke<TriggerItem>("create_trigger", { input }),
  updateTrigger: (id: string, input: TriggerInput) =>
    invoke<TriggerItem>("update_trigger", { id, input }),
  deleteTrigger: (id: string) => invoke<void>("delete_trigger", { id }),
  runTriggerNow: (id: string) => invoke<TaskItem>("run_trigger_now", { id }),
  answerClarification: (id: string, answer: string, dispatchNow = true,revision?: number) =>
    invoke<string|null>("answer_clarification", { id, answer, dispatchNow,revision }),
  listPlaybooks: () => invoke<PlaybookItem[]>("list_playbooks"),
  saveCustomPlaybook: (input: SaveCustomPlaybookInput) =>
    invoke<PlaybookItem>("save_custom_playbook", { input }),
  runPlaybook: (input: RunPlaybookInput) => invoke<TaskItem[]>("run_playbook", { input }),
  distillSopDraft: (input: SopDistillRequest) =>
    invoke<SopDistillDraft>("distill_sop_draft", { input }),
  getDailyDigest: () => invoke<DailyDigest>("get_daily_digest"),
  rotateWebhookToken: (clear = false) =>
    invoke<Bootstrap>("rotate_webhook_token", { clear }),
  getProjectMemory: (workDir: string) =>
    invoke<ProjectMemory>("get_project_memory", { workDir }),
  saveProjectMemory: (workDir: string, content: string) =>
    invoke<ProjectMemory>("save_project_memory", { workDir, content }),
  getTaskBoard: (filter?: TaskBoardFilter) =>
    invoke<TaskBoardData>("get_task_board", { filter: filter ?? null }),

  runAdvisorScan: () => invoke<AdvisorScanResult>("run_advisor_scan"),
  triggerAiReflection: (assignedTool?: string | null) =>
    invoke<TaskItem>("trigger_ai_reflection", { assignedTool: assignedTool ?? null }),
  listInsights: (status?: string | null, limit?: number) =>
    invoke<ProactiveInsight[]>("list_insights", {
      status: status ?? null,
      limit: limit ?? null,
    }),
  resolveInsight: (
    id: string,
    action: "accept" | "dismiss" | "snooze",
    feedback?: string | null,
  ) =>
    invoke<ExecuteInsightResult>("resolve_insight", {
      id,
      action,
      feedback: feedback ?? null,
    }),
  listMemoryItems: (scope?: string | null, status?: string | null, limit?: number) =>
    invoke<MemoryItem[]>("list_memory_items", {
      scope: scope ?? null,
      status: status ?? null,
      limit: limit ?? null,
    }),
  saveMemoryItem: (input: SaveMemoryInput) =>
    invoke<MemoryItem>("save_memory_item", { input }),
  confirmMemoryItem: (id: string) =>
    invoke<MemoryItem>("confirm_memory_item", { id }),
  deleteMemoryItem: (id: string) =>
    invoke<void>("delete_memory_item", { id }),
  getUserProfileMemory: () =>
    invoke<UserProfileMemory>("get_user_profile_memory"),
  saveUserProfileMemory: (content: string) =>
    invoke<UserProfileMemory>("save_user_profile_memory", { content }),
  listReflectionRuns: (limit?: number) =>
    invoke<ReflectionRun[]>("list_reflection_runs", { limit: limit ?? null }),
  recommendTool: (workDir?: string | null, tags?: string[]) =>
    invoke<ToolRecommendation | null>("recommend_tool", {
      workDir: workDir ?? null,
      tags: tags ?? null,
    }),
  consolidateMemories: () =>
    invoke<MemoryConsolidateResult>("consolidate_memories"),

  getCloudLlmConfig: () => invoke<CloudLlmConfig>("get_cloud_llm_config"),
  saveCloudLlmConfig: (input: SaveCloudLlmInput) =>
    invoke<CloudLlmConfig>("save_cloud_llm_config", { input }),
  testCloudLlmConnection: () =>
    invoke<CloudLlmTestResult>("test_cloud_llm_connection"),
  runCloudReflection: () =>
    invoke<CloudReflectionResult>("run_cloud_reflection"),
  getEmbeddingStatus: () =>
    invoke<EmbeddingIndexStatus>("get_embedding_status"),
  syncDocEmbeddings: () =>
    invoke<EmbeddingSyncResult>("sync_doc_embeddings"),
  hybridSearchDocuments: (keyword: string, docType?: string, limit?: number) =>
    invoke<DocumentHit[]>("hybrid_search_documents", {
      keyword,
      docType: docType ?? null,
      limit: limit ?? null,
    }),
  deleteCustomPlaybook: (id: string) =>
    invoke<void>("delete_custom_playbook", { id }),

  listEmployees: (enabledOnly = false) =>
    invoke<DigitalEmployee[]>("list_employees", { enabledOnly }),
  createEmployee: (input: EmployeeInput) =>
    invoke<DigitalEmployee>("create_employee", { input }),
  updateEmployee: (id: string, input: EmployeeInput) =>
    invoke<DigitalEmployee>("update_employee", { id, input }),
  deleteEmployee: (id: string) => invoke<void>("delete_employee", { id }),
  seedDefaultEmployees: (onlyIfEmpty = false) =>
    invoke<DigitalEmployee[]>("seed_default_employees", { onlyIfEmpty }),

  listChatGroups: () => invoke<ChatGroup[]>("list_chat_groups"),
  createChatGroup: (input: ChatGroupInput) =>
    invoke<ChatGroup>("create_chat_group", { input }),
  updateChatGroup: (id: string, input: ChatGroupInput) =>
    invoke<ChatGroup>("update_chat_group", { id, input }),
  deleteChatGroup: (id: string) => invoke<void>("delete_chat_group", { id }),
  listChatTopics: (groupId: string) => invoke<ChatTopic[]>("list_chat_topics", { groupId }),
  createChatTopic: (groupId: string, projectId: string, name: string) =>
    invoke<ChatTopic>("create_chat_topic", { groupId, projectId, name }),
  setChatTopicArchived: (groupId: string, topicId: string, archived: boolean) =>
    invoke<void>("set_chat_topic_archived", { groupId, topicId, archived }),
  listChatMessages: (groupId: string, limit?: number, topicId?: string | null) =>
    invoke<ChatMessage[]>("list_chat_messages", {
      groupId,
      topicId,
      limit: limit ?? null,
    }),
  sendChatMessage: (
    groupId: string,
    content: string,
    attachments?: AttachmentInput[],
    topicId?: string | null,
  ) =>
    invoke<SendChatMessageResult>("send_chat_message", {
      groupId,
      topicId,
      content,
      attachments: attachments && attachments.length > 0 ? attachments : undefined,
    }),
  readChatAttachment: (messageId: string, attachmentId: string) =>
    invoke<string>("read_chat_attachment", { messageId, attachmentId }),
  abortChatMessage: (messageId: string) =>
    invoke<ChatMessage | null>("abort_chat_message", { messageId }),
  cancelQueuedChatMessage: (groupId: string, messageId: string) =>
    invoke<void>("cancel_queued_chat_message", { groupId, messageId }),
  deleteChatMessage: (messageId: string) =>
    invoke<void>("delete_chat_message", { messageId }),
  editChatMessage: (groupId: string, messageId: string, content: string) =>
    invoke<ChatMessage>("edit_chat_message", { groupId, messageId, content }),
  clearChatMessages: (groupId: string, topicId?: string | null) =>
    invoke<number>("clear_chat_messages", { groupId, topicId }),
  getChatMessageLog: (groupId: string, messageId: string) =>
    invoke<string>("get_chat_message_log", { groupId, messageId }),
  saveChatToKnowledge: (
    groupId: string,
    title: string,
    messageIds?: string[] | null,
    tags?: string[] | null,
    topicId?: string | null,
  ) =>
    invoke<DocumentItem>("save_chat_to_knowledge", {
      groupId,
      topicId,
      title,
      messageIds: messageIds ?? null,
      tags: tags ?? null,
    }),
  saveChatToProjectMemory: (
    groupId: string,
    entry: string,
    section?: string | null,
  ) =>
    invoke<string>("save_chat_to_project_memory", {
      groupId,
      entry,
      section: section ?? null,
    }),

  listWatchFolders: () => invoke<WatchFolder[]>("list_watch_folders"),
  createWatchFolder: (input: WatchFolderInput) =>
    invoke<WatchFolder>("create_watch_folder", { input }),
  updateWatchFolder: (id: string, input: WatchFolderInput) =>
    invoke<WatchFolder>("update_watch_folder", { id, input }),
  deleteWatchFolder: (id: string) => invoke<void>("delete_watch_folder", { id }),
  scanWatchFolderNow: (id: string) =>
    invoke<WatchScanResult>("scan_watch_folder_now", { id }),
  listWatchFolderRecords: (folderId?: string | null, limit?: number) =>
    invoke<WatchFolderRecord[]>("list_watch_folder_records", {
      folderId: folderId ?? null,
      limit: limit ?? null,
    }),
  detectCommonWatchDirs: () =>
    invoke<DetectedWatchDir[]>("detect_common_watch_dirs"),

  saveQuickCaptureConfig: (cfg: QuickCaptureConfig) =>
    invoke<QuickCaptureConfig>("save_quick_capture_config", { cfg }),
  toggleQuickCapture: () => invoke<boolean>("toggle_quick_capture"),
  hideQuickCapture: () => invoke<void>("hide_quick_capture"),
  focusMainWindow: (
    tab?: string | null,
    taskId?: string | null,
    sessionId?: string | null,
  ) =>
    invoke<void>("focus_main_window", {
      tab: tab ?? null,
      taskId: taskId ?? null,
      sessionId: sessionId ?? null,
    }),
  quickChatAsk: (req: {
    requestId: string;
    prompt: string;
    toolKey?: string | null;
    employeeId?: string | null;
    sessionId?: string | null;
    enableWorkspaceMcp?: boolean;
    history?: Array<{ role: string; content: string }>;
    attachments?: AttachmentInput[];
    workDir?: string | null;
  }) => invoke<QuickChatLaunchResult>("quick_chat_ask", { req }),
  quickChatAbort: (requestId: string) =>
    invoke<boolean>("quick_chat_abort", { requestId }),
  listQuickChatSessions: (filter?: QuickChatSessionFilter) =>
    invoke<QuickChatSession[]>("list_quick_chat_sessions", {
      filter: filter ?? null,
    }),
  getQuickChatMessages: (sessionId: string, limit?: number) =>
    invoke<QuickChatMessage[]>("get_quick_chat_messages", {
      sessionId,
      limit: limit ?? null,
    }),
  createQuickChatSession: (params: {
    title?: string | null;
    targetType?: "tool" | "employee";
    toolKey?: string | null;
    employeeId?: string | null;
    engineLabel?: string | null;
    workDir?: string | null;
    enableWorkspaceMcp?: boolean;
  }) =>
    invoke<QuickChatSession>("create_quick_chat_session", {
      title: params.title ?? null,
      targetType: params.targetType ?? null,
      toolKey: params.toolKey ?? null,
      employeeId: params.employeeId ?? null,
      engineLabel: params.engineLabel ?? null,
      workDir: params.workDir ?? null,
      enableWorkspaceMcp: params.enableWorkspaceMcp ?? true,
    }),
  updateQuickChatSession: (sessionId: string, patch: QuickChatSessionPatch) =>
    invoke<QuickChatSession | null>("update_quick_chat_session", {
      sessionId,
      patch,
    }),
  deleteQuickChatSession: (sessionId: string) =>
    invoke<boolean>("delete_quick_chat_session", { sessionId }),

  getTunnelStatus: () => invoke<TunnelStatus>("get_tunnel_status"),
  startCloudflareTunnel: () => invoke<TunnelStatus>("start_cloudflare_tunnel"),
  stopCloudflareTunnel: () => invoke<TunnelStatus>("stop_cloudflare_tunnel"),
  revokeAllExternalCredentials: () =>
    invoke<Bootstrap>("revoke_all_external_credentials"),
  abortAndRollbackGitSync: () =>
    invoke<GitSyncStatus>("abort_and_rollback_git_sync"),

  saveUpdaterConfig: (cfg: UpdaterConfig) =>
    invoke<UpdaterConfig>("save_updater_config", { cfg }),
  checkAppUpdate: () => invoke<AppUpdateCheck>("check_app_update"),
  installAppUpdate: () => invoke<void>("install_app_update"),

  askKnowledgeBase: (params: {
    question: string;
    docType?: string | null;
    tag?: string | null;
    docIds?: string[] | null;
    limit?: number | null;
  }) =>
    invoke<KnowledgeQaResult>("ask_knowledge_base", {
      question: params.question,
      docType: params.docType ?? null,
      tag: params.tag ?? null,
      docIds: params.docIds ?? null,
      limit: params.limit ?? null,
    }),

  configureGoalObjective: (id: string, rule: ObjectiveRule) =>
    invoke<string>("configure_goal_objective", { id, rule }),
  updateGoalObjective: (id: string, objectiveId: string, rule: ObjectiveRule) =>
    invoke<void>("update_goal_objective", { id, objectiveId, rule }),
  deleteGoalObjective: (id: string, objectiveId: string) =>
    invoke<void>("delete_goal_objective", { id, objectiveId }),
  resolveGoalDecision: (id: string, decisionId: string, answer: string) =>
    invoke<void>("resolve_goal_decision", { id, decisionId, answer }),
  listGoals: (groupId?: string | null) =>
    invoke<Goal[]>("list_goals", {
      groupId: groupId ?? null,
    }),
  getGoalDeliveries: (id: string) => invoke<GoalDeliveries>("get_goal_deliveries", { id }),
  getGoalBoardDetail: (id: string) =>
    invoke<GoalBoardDetail>("get_goal_board_detail", { id }),
  suggestGoalPlan: (input: GoalInput) => invoke<GoalSuggestion>("suggest_goal_plan", { input }),
  createGoal: (input: GoalInput, stages: GoalMilestoneInput[]) =>
    invoke<Goal>("create_goal", { input, stages }),
  updateGoal: (id: string, input: GoalInput) =>
    invoke<Goal>("update_goal", { id, input }),
  updateGoalState: (id: string, currentState: string) =>
    invoke<Goal>("update_goal_state", { id, currentState }),
  updateGoalPlanningPhase: (id: string, planningPhase: string) =>
    invoke<Goal>("update_goal_planning_phase", { id, planningPhase }),
  upsertGoalMilestones: (
    goalId: string,
    milestones: GoalMilestoneInput[],
    planningPhase?: string | null,
  ) =>
    invoke<GoalMilestone[]>("upsert_goal_milestones", {
      goalId,
      milestones,
      planningPhase: planningPhase ?? null,
    }),
  deleteGoalMilestone: (goalId: string, milestoneId: string) =>
    invoke<boolean>("delete_goal_milestone", { goalId, milestoneId }),
  approveGoalPlan: (id: string, draftVersion: string, startNow = true) =>
    invoke<Goal>("approve_goal_plan", { id, startNow, draftVersion }),
  requestGoalPlanRevision: (id: string, feedback: string) =>
    invoke<Goal>("request_goal_plan_revision", { id, feedback }),
  updateGoalMilestoneBaselines: (
    milestoneId: string,
    baselines: MilestoneBaselineArtifact[],
  ) =>
    invoke<GoalMilestone>("update_goal_milestone_baselines", {
      milestoneId,
      baselines,
    }),
  compileGoalFinalReport: (id: string) =>
    invoke<GoalFinalReport>("compile_goal_final_report", { id }),
  completeGoalVerification: (id: string, saveToKb = false) =>
    invoke<Goal>("complete_goal_verification", { id, saveToKb }),
  deleteGoal: (id: string) => invoke<boolean>("delete_goal", { id }),
  runGoalHeartbeatNow: (id: string) =>
    invoke<ChatMessage>("run_goal_heartbeat_now", { id }),

  listCanonicalFacts: (params?: {
    workDir?: string | null;
    query?: string | null;
    status?: string | null;
    limit?: number | null;
  }) =>
    invoke<CanonicalFact[]>("list_canonical_facts", {
      workDir: params?.workDir ?? null,
      query: params?.query ?? null,
      status: params?.status ?? null,
      limit: params?.limit ?? null,
    }),
  listConflictTickets: (status?: string | null, limit?: number | null,offset=0) =>
    invoke<ConflictTicket[]>("list_conflict_tickets", {offset,
      status: status ?? null,
      limit: limit ?? null,
    }),
  resolveConflictTicket: (
    ticketId: string,
    decision: "accept_new" | "keep_old" | "dismiss",
    resolutionNote?: string | null,
  ) =>
    invoke<import("./types").ResolveConflictResult>("resolve_conflict_ticket", {
      ticketId,
      decision,
      resolutionNote: resolutionNote ?? null,
    }),
  getReviewInboxSummary: () =>
    invoke<import("./types").ReviewInboxSummary>("get_review_inbox_summary"),
};
