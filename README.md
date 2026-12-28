<p align="center">
  <img src="app/app-icon.svg" alt="WorkSinan" width="112" height="112" />
</p>

# WorkSinan · 司南

当前源码版本 **v0.4.3** · [已发布的安装包](https://github.com/Jeas-Code/WorkSinan/releases)

> 本地优先的 AI 工作指南针：把知识沉淀、会议待办、AI 工具调度与产物管理收拢到同一个桌面工作区。

![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)
![Tauri](https://img.shields.io/badge/Tauri-2.x-24C8DB)
![React](https://img.shields.io/badge/React-18-61DAFB)
![Rust](https://img.shields.io/badge/Rust-stable-000000)

WorkSinan（中文名「司南」）是一个基于 Tauri v2 的桌面应用。任务、文档与产物都保存在本地工作区。它可以把任务派发给本机的 Codex CLI、Claude Code、Antigravity 等 AI 工具，也可以通过数字员工与多员工群聊编排协同工作，或通过本地 MCP Server 与 Webhook 让外部客户端及自动化脚本反向领取任务、自动建单并回传结果。可选配置兼容 OpenAI 的云端模型，用于工作复盘、语义向量检索与云端数字员工对话及工具调用。

名字取自中国古代指南针「司南」：数据留在本地，方向交给 WorkSinan。

## 功能特性

- **任务看板（多维统计与效率透视）**：独立「任务看板」视图基于全库 SQLite 实时聚合（不受分页截断影响），覆盖六项核心 KPI（任务总量与完成率、累计 AI 执行时长与均耗时、端到端平均交付周期、一次通过率与平均轮次、进行中/待拍板与自动执行占比、Token/费用估算）、每日任务吞吐与执行耗时双模式趋势图、状态环形图与优先级分布、多维度效率对比矩阵（按 AI 工具 / 数字员工 / 分类标签 / 工作目录 / 优先级，含状态构成条与点击联动过滤）以及可排序任务明细（展示群聊来源与数字员工徽章）与「耗时排行 Top 10」。支持按时间范围（全部 / 近7天 / 近30天 / 本月 / 近90天 / 自定义）、状态、AI 工具、数字员工、任务来源（工作台任务 / 群聊 `@` 派发）、分类标签、工作目录、优先级与关键词组合筛选，并随任务状态实时刷新。
- **任务工作台与司南主动简报**：创建任务、挂载知识文档作为上下文（关联面板支持「从本地目录导入」，导入后自动勾选新文档），支持直接指派数字员工或一键派发给 CLI / 桌面 AI 工具；支持任务编辑与多次执行历史（token 用量与费用估算在「额度与工具监控」页按执行记录核对）。顶部提供可折叠的**司南主动简报**横幅，汇总最近 24 小时交付成果、待审核/待回复的 AI 提问、启用的定时触发器与工具额度提醒，并可一键跳转处理。详情抽屉分「产物 / 代码变更 / 附件 / 执行历史 / 运行日志」页签（任务绑定本地工作目录时自动展示「代码变更」Git Diff 审查页签，支持分支与文件变更统计、语法高亮与一键复制 Diff），支持最大化 / 还原切换与从触发按钮位置平滑弹出/收起，运行日志实时流式刷新并按轮次追加分隔线。任务列表支持关键词搜索（匹配标题、描述与所分配的工具）、状态筛选与分页加载（每页 50 条，未加载完时提示「剩余 N 条」并提供「加载更多」，不会静默截断）。
- **数字员工管理**：独立「数字员工」视图，支持为不同岗位创建专属 AI 员工，配置名称、唯一 `@handle`、角色定位、头像配色、人设提示词（`persona_prompt`）与最多 20 项技能 SOP（`skills`），以及默认工作目录与默认验收命令。支持两种执行模式：**`cli_agent`**（默认，绑定本地 CLI 工具并结合 MCP 能力执行，额度超限时自动按 `fallback_tools` 降级）与 **`cloud_llm`**（复用云端 OpenAI 兼容模型，支持最多 8 轮 Function Calling 进程内直接调用工作台工具）。提供三级权限级别（`readonly` / `workspace` / `full_local`）与 MCP 工具白名单控制。首次启动自动初始化三名内置预设员工——**Jase**（`@Jase`，AI 开发工程师）、**晓诗**（`@晓诗`，代码审查与测试工程师）与**司南资料官**（`@资料官`，知识库与会议管家），并支持幂等补齐；任务、群聊和私聊会在员工上下文中加入人设、技能和已填写的交付物与职责边界。
- **多员工群聊编排**：独立「聊天群组」视图，支持组建多数字员工协作群组、置顶、配置群默认工作目录与历史上下文条数（默认 15 条，支持 1–100 条自定义），消息支持附带图片与多格式文档附件（存 `data/attachments/chat-<msg_id>/`）。用户自己发送的消息卡片支持**右键菜单**：一键复制内容、重新编辑或删除消息；「重新编辑」会把正文载回输入框，发送后替换原消息、移除其旧回复并重新触发被 `@` 的员工，「删除消息」会连同该消息的员工回复一起删除。在群聊中可按顺序 `@` 多个数字员工（如 `@Jase ... @晓诗 ...`）或使用 `@all` / `@全体` / `@全体成员`，编排器按提及顺序去重并**串行接力执行**（后一位员工自动看到前一位的回复与关联任务 ID）。执行前自动构造 `CHAT_CONTEXT.md`（首跳聚合群组信息、员工人设/技能、项目长期记忆卡、个人工作画像、历史群聊记录与 FTS5 召回文档；A2A 第 1 跳及后续跨员工接力自动切换为增量交接模式，跳过重复静态背景并压缩历史窗口以节省多跳 Token；`cloud_llm` 模式多轮对话自动将精确输入/输出 Token 写入额度流水），实时将 Codex / Claude Code / Antigravity JSONL 事件与云端工具调用解析为中文可读执行过程，在回复气泡内展示动态交互进度条、四阶段里程碑筛选（准备 / 分析 / 执行 / 生成）、实时耗时计时器与可折叠步骤时间线（原始完整流仍留存 `run.log` 供「运行日志」排查）、支持随时手动中止（按进程组回收整棵 CLI 进程树，避免中止后同目录写锁被孤儿进程占住导致后续消息排队不执行），并自动识别回复中的真实任务 UUID 渲染为可跳转的任务卡片。群聊编排支持**可控并行与保序展示**：锁粒度已从群级串行锁细化为「`full_local` CLI 同目录写锁」（`cloud_llm` 员工、只读/工作区员工及不同工作目录的指令可直接并行，仅对同一本地目录的写操作自动排队防踩踏）；云端员工单轮批量 `dispatch_task` 会并发派发并由 `JoinSet` 并发等待（遇本轮或跨群/工作台同目录及并发上限冲突时自动排队等待释放并补发），完成后严格按原始调用顺序回填结果；前端渲染层按 `replyToId` 将回复稳定锚定在对应用户消息正下方，确保并行任务即使乱序完成也始终按指令顺序展示。群聊回复占位与真实任务并发配额相互隔离（不会因群聊执行占满并发位而阻塞 `dispatch_task`）；云端员工派发后台任务后最长实时等待 180 秒并每 3 秒推送状态与进度，超长后台任务完成后自动将结果与 `RESULT.md` 摘要回传至原群组，并优先**原地更新**触发该任务的同一张消息卡片避免刷屏重复。消息卡片采用群聊专用紧凑 Markdown 排版（`compact` 模式，放宽回复宽度至 `94%`、宽表格自动包裹横向滚动容器、长哈希与行内代码自动断行防截断，并适配浅色/深色模式）。当非当前查看的群组或离开群聊视图期间收到数字员工新回复（完成或失败）时，对应群组卡片与左侧导航「聊天群组」入口会实时显示微信风格红点与未读回复数量（超出 99 显示 `99+`），点击切入群组后自动清零。
- **任务状态、进度、产物校验与重启接管**：状态固定为待办（`todo`）→ 执行中（`running`）→ 待审核（`waiting_review`）→ 已完成（`done`）或失败（`failed`），审核打回会退回待办并保留上次的审核备注。筛选栏展示各状态数量，存在失败任务时角标标红。CLI 输出百分比时优先采用，未输出时按运行时长渐进到 92%，收尾才置 100%，进度条不会长时间停在起点。CLI 退出码为 0 时仍会校验产物目录中至少存在一个非空有效交付文件（排除内部上下文文件与 `run.log`），防止因权限受阻或环境缺失静默空跑后误标成功；执行失败时同步把最新失败原因写入审核备注。应用异常退出后重启，仅把遗留的本地 CLI 执行中任务复位为失败并结束未收尾的执行记录；桌面工具与 MCP 领取的外部执行任务会被**自动接管**（恢复 `running` 占位并重新挂上产物监听），避免误判失败或令 `claimToken` 失效。
- **任务自治闭环（优先级 / 依赖链 / 验收门禁 / 自愈重试 / 澄清协作）**：
  - 新建或编辑任务展开「高级自治设置」，可配置**调度优先级**（普通 / 高优先 / 紧急，巡检优先派发高优先级任务）、**前置依赖链**（`depends_on`，支持搜索并多选已有任务，前后端自动拦截循环依赖；卡片实时高亮「前置失败阻塞 / 等待前置 / 前置已就绪」，全部前置完成后自动解锁派发并把前置任务的 `RESULT.md` 结论注入下游上下文）、**自动验收门禁命令**（`verify_cmd`，CLI 正常退出后在工作目录执行，最长等待 10 分钟）、**验收通过自动完成**（`auto_approve`，通过后直接流转 `done` 无需人工点击）以及**失败 / 验收不通过自动自愈重试**（`max_retries`，UI 可选 0–3 次、后端上限 5 次；失败、超时或验收不通过时自动把错误摘要写入审核备注并退回 `todo` 重跑）。
  - **人机澄清协作**：AI 执行遇到需求歧义或高风险决策时，可通过 MCP `request_clarification` 挂起任务、释放并发位并向用户提问；用户在简报或任务卡片提交回复后，答案自动注入上下文并可一键立即重跑。
- **Playbook 流水线**：内置四套多阶段模板——「代码修复与单测流水线」（复现定位根因 → 编码实现与验收门禁 → Diff 审查与交付摘要）、「深度调研与知识沉淀流水线」（资料收集与大纲 → 撰写完整报告并经 MCP 沉淀至知识库）、「项目进度与日报整理」以及「视频生产与多模态抽帧质检流水线」（分镜脚本 → 媒体 MCP 配音/生图与 `ffmpeg` 合成 → VLM 抽帧质检与自动打回/放行）；同时支持在流水线弹窗中**新建、编辑、复制编排与删除自定义 Playbook 模板**（`custom_playbooks`），可自由增删子任务步骤、上下调整顺序，并为每个阶段独立配置提示词模板（支持 `{topic}` 占位符）、指派数字员工、指定 CLI 工具、自动验收命令与自动流转开关，一键生成带 `depends_on` 依赖链的串联任务。
- **任务自动执行开关与智能路由**：新建 / 编辑任务时可勾选「允许主动巡检自动执行」；勾选且分配到 CLI 工具的任务会被巡检领走，未指定工具时巡检会**自动路由**首个额度未超限的 CLI 工具。桌面工具与未勾选的任务只在手动派发时运行，避免误触发消耗额度。
- **任务附件**：新建/编辑任务时可以把文件**拖进描述框**、**直接粘贴截图**，或点「添加附件」选择本地文件；附件会复制进工作区 `data/attachments/<任务 ID>/`，重名自动加后缀，单个文件上限 50MB。详情页「附件」页签可按列表预览（图片直接显示、文本看原文、其他类型提示不可预览）。任务执行中不允许增删附件，避免派发内容与磁盘不一致。
- **附件带进 CLI / AI 客户端**：派发桌面工具时，系统剪贴板写入完整纯文本（含任务标题、描述、上下文文件路径与全部附件绝对路径，不再混写 `CF_HDROP`，避免 Electron / Chromium 客户端优先消费文件对象而拦截丢弃 Prompt）；产物目录的上下文文件也会列出「任务附件」清单（名称、类型、大小、绝对路径），且 10MB 内的文本与 `.docx` / `.xlsx` / `.pptx` / `.pdf` / `.zip` / `.csv` 附件会自动提取正文内联到上下文中供 AI 直接阅读。若目标客户端需要直接粘贴图片/文件本体，可点击任务卡片与详情页的「复制附件」按钮单独复制文件对象（Windows 写 `CF_HDROP`，macOS / Linux 退化为路径文本）。
- **本地工作目录与项目长期记忆卡（`MEMORY.md`）**：可为任务指定一个本地项目目录，CLI 工具直接以该目录为工作根目录运行，AI 可按任务要求检索资料并修改其中的代码；产物仍隔离写入 `outputs/<task_id>/`。未指定时回退到产物目录，不会误伤工作区。选过或手输过的目录会进入「历史」下拉（保留最近 8 个，可单独移除，仅存本机），下次新建任务一键复用；macOS 上桌面工具按 `.app` 包唤起，CLI 工具会补查 Homebrew、`~/.local/bin` 等常见路径，从 Finder 启动也能找到命令。每个工作目录支持维护**项目长期记忆卡**（隔离存于 `data/memories/<项目名>-<哈希>.md`，绝不污染外部 Git 仓库；若仓库根目录存在手写 `MEMORY.md` 则自动合并读取，总预算按上下文档位动态分配（最高 8,000 字符），超限时采用「头部核心规范 + 尾部最新条目」双端保留截断，防止最新沉淀的约束被丢弃），可在任务表单工作目录旁直接编辑，也可由 AI 通过 MCP `update_project_memory` 追加。
- **任务导入与导出**：工作台可将当前筛选结果导出为 JSON（保留标签、优先级、依赖链与自治设置）、带 UTF-8 BOM 的 CSV，或 Markdown `- [ ]` 清单；也可从这三种文件批量导回。单文件上限 10MB、单次最多 2000 条。默认跳过与现有任务 ID 或「标题+描述」完全相同的条目，导入后的执行中状态会复位为待办。
- **司南参谋与数字员工自进化**：在任务工作台打开记忆与复盘面板，维护个人工作画像（`data/memories/_user_profile.md`，上下文注入预算 1,500 字符）、分层记忆（个人偏好 / 项目约定 / 避坑经验 / 工具路由）与复盘记录。规则扫描可自动发现遗漏待办、异常工具与**数字员工高频打回/重试教训**，生成可一键采纳的**数字员工技能 SOP 自进化提案**（采纳后自动写入员工 `skills` 并立即生效）；配置云端模型后可做深度工作复盘，并把知识库与会议长文档按章节/段落分段切片编码为向量做混合检索（命中后直接展示对应章节片段）。云端密钥只写在本机 `config/cloud_llm.json`（权限 0600），接口返回给界面时不带明文。
- **任务分组与标签**：列表支持按「创建日期」（今天 / 昨天 / 近一周显示星期几 / 具体日期）、按「流水线批次」（自动按 `depends_on` 连通链将多阶段串联任务聚合成可折叠批次卡片，展示步骤接力进度条与拓扑顺序，独立任务归入「独立任务」）、按本地工作目录（未指定目录归入「未指定目录」）或按自定义分类标签分组展示（未打标签归入「未分类」，挂多个标签归入首个标签）。标签在新建/编辑任务时可直接输入创建（单个任务最多 6 个、名称最长 16 字符，超出会被前后端同时拦下），颜色由名称哈希决定，无需额外配置；删除标签会同时从所有任务上移除。
- **产物管理**：产物按 `outputs/<task_id>/` 隔离，清单最多递归 3 层、500 个文件，超限时明确提示「还有更多」而不是假装列全；`RESULT.md` 固定置顶，`run.log`、`AGENTS.md` 等内部文件不混入产物列表。应用内可预览 Markdown / 文本 / 图片（图片 5MB、文本 2MB 上限，超出时提示到目录查看），也可直接打开产物目录。
- **产物审核闭环与知识沉淀**：执行结束后在应用内预览产物（Markdown / 文本 / 图片），支持「通过」或「打回待办」并记录审核备注；审核通过时可一键勾选「将交付结论（`RESULT.md`）沉淀至知识库」，待审核与已完成任务的详情抽屉顶部也提供「沉淀知识库」按钮，自动生成带前置元数据的知识文档并触发后台向量同步，供后续任务复用。桌面工具派发后进度先落在 10%（等待接手），本次执行的 `claimToken` 会写入上下文文件，桌面 AI 可据此通过 MCP `report_progress` 回传真实阶段；未回传时产物落盘会把进度自动推进到 80% / 90%。执行完毕后用「标记桌面执行完成」主动收尾（生成 `RESULT.md` 并转入待审核），不必等 30 分钟的监听窗口超时。
- **主动工作引擎与定时触发器**：
  - 按设定间隔自动扫描定时触发器与待办任务，按优先级、前置依赖链与并发上限自动派发；桌面与 MCP 外部任务同样占用并发位，且对**同一本地工作目录自动执行并发互斥**（不同项目目录可并行，同目录自动串行排队，防止多 CLI 任务互相覆盖仓库文件）。支持配置 **自动召回文档数**（派发与群聊编排前按任务/消息内容自动补全相关知识/会议文档，配置云端向量模型后自动升级为 **FTS5 + 语义向量混合检索**，文档新增或更新后在后台静默增量同步向量，默认 3 篇）、**历史同类成功案例自动召回**（按同工作目录、共享标签与标题关键词自动检索最多 2 份已完成的 `RESULT.md` 作为 Few-Shot 参考注入上下文）、**CLI 默认超时熔断**（默认 1800 秒，防止子进程无限挂起，可按工具覆盖）与**新会议纪要自动提取 `- [ ]` 待办**。巡检同时内置低频自动维护：每 6 小时自动运行零 Token 司南规则体检（发现遗漏待办/异常重试并推送建议），每 24 小时自动执行记忆库去重合并与陈旧归档。设置页展示上次巡检、派发数量、跳过原因与下次巡检时间。
  - **定时触发器（周期自动建单 / 定时流水线）**：在「系统设置」页创建每日固定时刻（`daily`，`HH:MM`）、每周指定星期/工作日/周末（`weekly`，如 `workdays 09:00`、`1,3,5 18:00`）或固定间隔（`interval`，5–10080 分钟）触发器，支持生成单个待办（可指派数字员工 `employee_id` 自动继承其工具、工作目录与验收命令）或直接绑定 Playbook 流水线模板（`playbook_id`），任务标题/流水线主题与描述支持 `{date}` 占位符，可绑定关联知识库 / 会议文档（`context_doc_ids`），配置自动派发、验收命令与自动完成，也支持「立即试跑」随时验证。
- **知识库（FTS5 + 语义向量混合检索、跨文档问答与上下文预算）**：以 Markdown + YAML Frontmatter 沉淀资料，全文检索采用 **SQLite FTS5 + BM25 相关性排序**（内置纯 Rust CJK 预处理，零词典依赖支持单字 / 双字 / 中英混排短语检索，标题 / 标签 / 摘要 / 正文加权排序，无命中时自动回退 `LIKE`），配置云端向量模型后前端搜索栏与 MCP 自动升级为 **FTS5 + 语义向量 RRF 混合检索**，新建、保存、导入与群聊沉淀的文档均在后台静默增量同步向量索引；内置**知识库跨文档问答抽屉**，可按文档类型、标签或指定文档范围发起问答，已配置云端模型时生成带 `[1]`/`[2]` 原文引用的综合回答，未配置时自动降级返回相关原文摘录。支持标签筛选、文档重命名（自动同步更新已关联任务的文档引用 ID）、标签编辑、保存历史版本（保留最近 20 份，可先预览再一键恢复）、系统编辑器打开；编辑器提供「编辑 / 分屏 / 预览」三种视图（支持 HTML / SVG 代码块沙箱实时预览与源码切换，内置页签状态、正文与资源 LRU 缓存实现页面秒切，且后端文档读写均异步化并按文件 mtime 增量同步），有未保存修改时切换文档、重命名或恢复版本都会先确认。工具栏的「导入文件 / 导入目录」可把本地资料批量导入（支持 md / txt / csv / Word / Excel / PowerPoint / PDF / ZIP 压缩包 / 结构化文本转 Markdown，以及图片与音视频资源归档至 `data/assets/` 并通过 `worksinan-asset://` 内嵌预览或播放）。派发生成上下文文件时内置**三级上下文预算档位**（`light` 轻量省流 / `standard` 标准均衡 / `deep` 深度全量，文档总预算最高 36,000 字符、单篇上限 12,000 字符），按任务复杂度与返工状态自动推断（清洗/巡检/日报与打回返工自动切至 `light` 档，返工时自动注入上轮 `RESULT.md` 精简基线），超限自动保留标题大纲与截断摘要或降级为索引卡片，引导 AI 通过 MCP 按需精读全文。
- **会议中心、智能提炼与双目录实时监听**：记录会议纪要，支持一键「智能提炼」（优先调用云端模型、未配置或离线时自动回退零 Token 规则引擎），结构化输出**核心结论摘要、关键决策、风险卡点与显性/隐性行动项**，可一键将摘要插入纪要顶部、将关键决策沉淀为长期记忆，或批量创建带会议上下文的任务；同时保留「提取待办」快速转换 `- [ ]` 与「导入文件 / 导入目录」批量导入。`data/meetings/` 与 `data/knowledge/` 两个目录均被实时监听，外部新增或编辑 Markdown 文件会自动同步入库（会议纪要新增时弹出通知并自动提取隐性决策与风险，开启 `auto_extract_meeting_todos` 后还会自动提取 `- [ ]` 生成带「会议待办」标签的任务）。
- **外部监控目录（Watch Folders）**：在「系统设置」页可添加只读外部监控目录（例如微信 / 飞书的本地文件下载目录），内置一键探测本机常见微信（Windows/macOS 3.x 与 4.x）及飞书下载路径，并强制阻止与工作区重叠避免死循环。实时监听经 1500ms 防抖、写入稳定性校验并自动忽略临时/隐藏/Office 锁文件后，自动将 `.md` / `.txt` / `.csv` / `.docx` / `.xlsx` / `.pdf` 转为 Markdown 入库；支持指定目标分类（`knowledge` / `meeting` / `auto` 按文件名会议关键词自动分流）、目标子目录与自动标签。采用 **SHA-256 内容哈希全局去重**（避免多群转发副本重复入库），同路径文件更新时自动覆写原目标文档并在 `document_versions` 留存历史快照，同时支持手动立即扫描与查看同步记录。
- **额度与工具监控（含全栈流量监控、本地 API 转发网关与 Web 端 AI 采集）**：内置 Codex CLI、Claude Code、Antigravity CLI、Codex Desktop、Antigravity IDE、Claude Desktop、Gemini Desktop、WorkBuddy、TRAE CN、Cursor 十个工具预设；进入页面和点击「刷新探测」时仅检查配置路径、系统 PATH 与 macOS 应用包，不执行 AI 工具或启动脚本。能从 macOS 应用包读取版本时显示版本，否则显示检测到的路径。Windows 流量采集命令在后台运行，不弹出终端。新增**流量监控**板块，提供四通道完全独立的本地监控能力：① **内置本地 HTTP API 转发网关**（默认 `127.0.0.1:18766`，仅监听本机回环、支持一键启停与零延迟 SSE 流式透传），支持一键扫描本机 `~/.claude` / `~/.codex` / `~/.gemini` 配置同步上游路由与默认模型（绝不保存 API Key），精确捕获每个 AI 工具实时调用的**具体模型名**、供应商、请求站点、本机 IP 与路由方式、请求/响应流量字节、输入/输出/缓存命中 Tokens、首字延迟（TTFT）、输出速度（`tok/s`）与 HTTP 状态码；② **本机原生会话采集**，只读解析 Codex、Claude Code 与 Gemini CLI 写入本地的原生会话日志提取模型与 Token/缓存统计；③ **浏览器 Web 端 AI 采集端点**（`POST /ingest/web`，严格校验本机与白名单 AI 站点 Origin），接收 Gemini Web / AI Studio / ChatGPT Web / Claude Web / DeepSeek Web 请求元数据；④ **底层 Socket 实时网络连接监控**，自动探测当前运行中的所有 AI 工具（覆盖 **CLI、桌面客户端与浏览器访问的 Gemini / ChatGPT / Claude / DeepSeek 等 Web 端 AI 站点**，macOS 下自动在 `netstat -n -v` 与 `lsof -F` 间回退），实时展示本机网卡 IP、系统代理/TUN 状态、各工具活跃连接与流量消耗，支持 3 秒自动刷新与多维筛选。同时统计近 5 小时 / 今日 / 本月的调用量与月度 Token、费用，按阈值分为「正常 / 接近上限（默认 80%）/ 已超限」，超限时若配置了 `fallback_tools` 会**自动降级切换**至可用备用 CLI 并通知，否则拒绝派发；结构化用量解析失败时显式标注「未取到」，达到阈值触发系统通知。支持人工校准 Token 与费用、重置单个或全部工具统计，并按条查看最近 120 条消耗流水。
- **云端大模型直跑与桌面应用自动化**：配置云端 OpenAI 兼容模型后，任务工作台与主动巡检可直接选择 `cloud_llm` 后台直跑模式（复用数字员工权限边界、进程内 MCP 工具调用与多模态图片附件，直接生成 `RESULT.md`，并精确记录每轮输入/输出 Token 至额度流水）；在「系统设置」可为每个桌面 AI 应用独立配置唤起后自动粘贴（`auto_paste`，默认延迟 1800ms）、自动发送（`auto_submit`）与 MCP 精简领取口令（`mcp_short_prompt`）。
- **图片与扫描件 OCR 识字**：导入图片/扫描件 PDF 时若本机已安装 `tesseract`（及可选 `pdftoppm`）会自动离线提取中英文文字进入 FTS5 索引；知识库与会议编辑器也支持一键「OCR 识字」（本地优先，云端视觉模型兜底）。
- **外部 IM 双向触达、内网穿透与双机同步**：支持配置飞书 / 企业微信 / 钉钉 / 自定义 Webhook 群机器人，在任务发起澄清、待审核或失败时自动推送通知（飞书配置公网回调后自动升级为带审批按钮的交互卡片），并通过 `/webhook/im/feishu`、`/webhook/im/dingtalk`、`/webhook/im/wecom` 及 `POST /webhook/task/reply` 接收手机端远程审批、回复澄清与文本指令；内置本机 `cloudflared`（一键启停 Cloudflare Quick Tunnel）与 `tailscale` 探测辅助打通公网回调；「系统设置」同时内置 Windows / macOS 双机同步（Git 工作区一键同步与纯 Rust ZIP 快照导入导出）。开启公网回调后，同端口 MCP 请求必须携带 Webhook Token，避免临时公网地址成为未鉴权的任务执行入口。
- **本地 MCP Server、原生联网检索与外部 MCP Hub**：在 `127.0.0.1:18765` 提供 Streamable HTTP MCP，提供 **34 个工具**覆盖知识库浏览/FTS5 检索/精读/沉淀/批量导入、长期目标结构化看板/里程碑两阶段验收/最终交付报告汇编（`get_goal_board` / `upsert_goal_milestones` / `resolve_milestone_review` / `compile_goal_report`）、L1/L2 业务事实治理与冲突工单（`submit_fact_candidate` / `list_canonical_facts` / `list_conflict_tickets` / `resolve_conflict_ticket`，支持按 `goal_id` 跨阶段隔离与统一口径）、原生联网检索与网页抓取（`web_search` / `fetch_webpage`，内置 SSRF 拦截）、任务全局查询/待办领取/进度/完成/失败、子任务拆解、立即派发与产物回收、审查结论回写、审查员权限控制打回返工与最大返工护栏、项目记忆追加、人机澄清提问、参谋建议回写以及本机应用外观/主题与壁纸热切换，并支持挂载外部 `http` / `stdio` MCP Server（自动以 `ext__<server>__<tool>` 命名空间聚合）；同端口提供 `POST /webhook/task` 自动建单、`POST /webhook/task/reply` 远程澄清/审批接口及 `/webhook/im/{feishu,dingtalk,wecom}` 双向回调接口（支持签名校验、Bearer 令牌或 `X-WorkSinan-Token` 鉴权）；附带 stdio 桥接器，兼容仅支持 stdio 的客户端。设置页可一键重启服务、生成 Webhook Token、复制 JSON / CLI 接入命令，并自动探测 Claude Desktop（含 Claude-3p）与 Antigravity 的配置文件后把 `worksinan` 条目合并进 `mcpServers`（写入前备份为 `*.json.bak`）。跨域请求仅接受本机回环来源，其他 Origin 直接拒绝。
- **回收站**：删除的知识库 / 会议文档与任务产物会先移入 `trash/` 并记下原始路径；设置页可逐项恢复（原位置已有同名文件时不覆盖）或一键清空，误删可挽回。
- **多主题外观、悬浮快记直连 AI 与桌面体验**：内置 **11 套主题皮肤**（海洋、枫叶、雨林、星空、沙漠、樱雾、赛博夜景、白皑雪山、竞速赛车、SpaceX、极简），每套均带专属矢量氛围背景点缀并支持独立搭配浅色 / 深色 / 跟随系统模式；支持上传本地图片（JPG / PNG / WebP / GIF，上限 20MB，存本机 IndexedDB）作为自定义壁纸，并可自由调节主界面、菜单栏、卡片毛玻璃不透明度及背景模糊度与遮罩浓度；侧边栏底部提供**快捷换肤弹窗**，随时实时切换；也可让 AI 通过本机 MCP 的 `get_app_appearance` / `update_app_appearance` 直接查询与热切换皮肤、明暗模式、清除自定义背景图或调整毛玻璃参数，正在运行的界面即时生效无需重启。支持全局快捷键（默认 `CommandOrControl+Shift+Space`，可在设置页自定义）或托盘菜单随时唤起独立透明置顶的**悬浮快记与直连 AI 快捷对话窗口**（对话自动持久化至 SQLite，支持在悬浮窗历史抽屉或主窗口「聊天群组 → AI 私聊记录」按 AI 工具/数字员工、会话内容与创建日期检索并随时续聊；支持按需开启「知识库 & MCP」直连本地知识库、会议纪要与项目 MCP 工具（Claude Code CLI 会自动挂载本机 MCP 配置，无需手工改客户端配置文件；CLI 直跑默认 360 秒超时、上限 600 秒，空闲 120 秒无输出即中止，超时会保留已输出的部分内容与完整日志路径），也可一键转为正式任务）。同时具备单实例运行（重复启动只聚焦已有窗口）、系统托盘、原生通知、剪贴板复制、记忆窗口大小与位置、以及「系统设置」内可配置更新源与公钥的在线检查/安装更新能力；关闭窗口只是隐藏到托盘，调度器与 MCP 服务继续运行，需从托盘菜单「退出 WorkSinan」才真正退出；可在设置页开启开机自启（macOS 走 LaunchAgent，Windows 写注册表）。

### 长期目标与跨岗位协作

1. 在「长期目标」或「聊天群组」新建目标。填写标题，补充数量、工作范围和验收标准，表单会生成可调整的总预算、负责人、阶段执行人和独立复核人。总览可自动匹配群组或手选，群聊只用当前群。创建时连同里程碑一起保存为待审批草案。批准前可编辑阶段和标准，批准窗口再次列出工作目录、命令、总预算、已用量和分工。期间草案变化需要重新核对。
2. 展开目标，在「执行授权与验收」添加、编辑或删除关联里程碑的验收项（规划或待审批阶段可用；已有提交证据或运营记录的验收项不可删除，且锁定类型、关联阶段与文件名）。同一阶段的文件名须唯一。成果交付填写约定文件名。业务指标填写观察期、单位及目标下限，使用期末 JSON 的分子除以分母。每日运营须与成果和指标分开设置阶段，按设备本地日期逐期建单，每个目标每次巡检最多补建 100 单。结束日留空表示持续运营，该阶段会保持开启。
3. 审批记录保存当时的团队与阶段。巡检为获批进行中的空阶段生成工作单，优先使用指定负责人，否则按技能匹配、负荷和历史完成量选择。分配的任务接续已完成阶段的依赖，未领取任务原岗位停用时尝试改派。需要用户决定的事项可在目标详情回复。回复不能扩大授权。
4. 要求复核的阶段由不同于执行人的启用审核岗位验收。独立审核不可用或建单失败会阻塞，不能直接放行。驳回后，在允许自动执行且未达到返工上限时重新入队。验收通过后进入下一阶段。目标只能经整体验收完成，未决冲突、缺件、旧版本、未达目标或持续运营中的事项会阻止结案。
5. 任务归属在编辑时保留。修改要求、附件、目录、依赖或验收命令会重新进入审批。删除目标前应等在途任务结束，解除关联时停用自动执行。已有任务的阶段不能直接删除。暂停会阻止新的目标任务派发，已启动的外部操作需另行核对。
6. 启用主动巡检后，目标任务完成、失败、进入待审或用户回复决策时可提前唤醒目标队列，不提前执行普通待办。额度不足或缺少可用员工时保留待处理事件。事件唤醒先保留 30 分钟，最后一轮回复成功保存后才确认。进度百分比和空站会不算实质进展。新目标按全程 Token 预算累计，跨日不重置，也不设每日轮次上限。单轮接力上限为 1–8 跳，默认 3 跳。新目标只统计关联任务和目标发起的群聊接力，普通群聊不会自动扣减新目标的总预算。按工具回报结算，已包含在输入中的缓存也会计入。一次云端任务或回复可能包含多轮请求，结束后合并记账，在途用量可能超出预算。额度用尽后暂停启动新的目标任务和接力，调高总预算并重新批准即可继续，已经使用的额度保留。重新批准不会跳过正在复核或已阻塞的阶段。升级前的目标沿用原日预算和轮次上限，按本机日期重置。如需转换，从「长期目标 → 编辑目标 → 估算全程预算 → 改用建议总预算」切换，核对金额再保存。已记账的用量、原有分工和工作单保留，执行中的目标须重新审批。保存后不再切回日预算。
7. 「长期目标」新建表单的停滞告警默认 120 分钟，启用范围为 5–1440 分钟。填 0 仅关闭告警，仍可自动派工和按日建单。里程碑的「验收中」和「已完成」由系统更新，不能在编辑器中直接指定。
8. 总览卡片的进度条只表示完成度。未结项时按已完成阶段数除以总阶段数显示「阶段完成度」，尚无阶段时显示「待拆解」。阶段全部完成仍需整体验收，结项后显示「目标完成度 100%」。旁边分别列出阶段和工作单完成数。Token 预算使用率、用量和余额单列，按全程或旧目标的当日额度计算，余额无需用完。超额时显示实际超出量。
9. 「立即站会」让牵头人在群聊里核对进展、处理阻塞并安排下一步，会消耗 Token。总览、群聊侧栏和工作台简报仅在目标进行中、无需等待计划审批且 Token 预算可用时显示站会按钮。旧目标当天的协作轮次用完后也会隐藏该按钮，手动发起时后台会在写入群消息前复查额度。已完成目标不再显示恢复巡检。
10. 在目标标题旁、群聊目标卡或工作台简报里的已完成目标上点「查看交付成果」。优先预览看板提及且能匹配到关联工作单的文件。左侧可切换阶段交付、系统汇总的最终交付报告、其他工作单文件和工作单摘要。看板中单独一行的「交付文件 + 绝对路径」和展开里程碑后的基线文件名也可点击。支持 Markdown、文本和图片预览。点击「打开所在文件夹」可直接定位到文件所在的子目录。每张工作单最多列出 500 个文件、下探 3 层子目录，文本超过 2 MB、图片超过 5 MB 和二进制文件请在文件夹中查看。

#### 如何估算预算与选择岗位

- 本地规则读取标题、说明和验收标准，识别资料检索、多部分交付、专业判断、验证复核、跨团队协作五类工作。每命中一类加 1 分，每 250 个字符加 1 分（最多 4 分），另按识别到的最大批量增加分值（数量减一，最多 20 分，字数按千字折算）。0 分建议一个交付阶段，1 分增加前期梳理，2 分及以上再安排校核与定稿。研发类内容使用需求分析、实现和回归验证分工。
- 单项轻量交付按执行、复核共 2 次估算。多阶段预计调用次数为 2 次协调、每阶段 3 次执行与检查、再加工作量分值。取本机最近 60 笔非零长期目标 Token 记录的中位数作为单次估值，限制在 2 万至 200 万之间。少于 3 笔时按 18 万估算。建议总预算为预计次数乘单次估值，再预留 20%，向上取整到万。可填写其他正整数或恢复建议值。估值只供规划，持续运营应按观察周期调整。工具自身的请求数、月度额度等独立限制仍生效。
- 匹配时优先考虑主题、岗位、部门、标签、技能、简介和交付物，再参考在途负荷与历史完成量。仅使用群内启用、分工明确、非只读且已绑定执行工具或使用云端模式的员工。空成员列表沿用全员范围。优先保留独立审核岗，要求具备审查资格及验收工具权限。缺岗时可先存草案，需在批准前补齐要求复核的岗位。新目标批准后由调度器根据里程碑直接建单，审批本身不再同时触发站会和事件检查。全程预算下，已有自动工作单待执行或运行中时，常规完成和送审事件暂缓唤起额外的模型检查。失败、澄清及停滞告警等事件优先于常规交接进入待处理列表。

**当前边界**　工作目录和工具的实际权限仍受本机 CLI 及云端配置影响。审批不能替代操作系统隔离。双节点调度权交接仅在本地隔离库中演练，未提供生产设备配对或远程传输服务。主机退出或关机期间本机不工作。尚未通过真实双机和 14 天验收。

## 界面导览

左侧导航固定九个入口，覆盖从知识沉淀、长期目标协同、多员工群聊、任务调度到效率复盘的完整链路：

| 页面 | 主要用途 |
| --- | --- |
| 任务工作台 | 查看司南主动简报（含长期目标、每日站会进展与结项成果入口）、新建待办或拉起 Playbook 流水线、指派数字员工、配置高级自治策略与项目记忆卡、关联文档与附件、回复 AI 澄清提问、查看进度与日志、审核产物 |
| 任务看板 | 按时间、状态、AI 工具、数字员工、任务来源（工作台 / 群聊）、分类标签、工作目录与优先级多维统计任务量、执行时长、交付周期与效率排行 |
| 长期目标 | 跨群管理计划审批、岗位分配、验收项、待决策事项、周期站会、单轮 `@` 接力跳数、内容强度估算与累计总预算、阶段完成度与预算使用率、交付成果预览、活状态看板行内编辑、发起站会和直达群聊 |
| 聊天群组 | 创建多数字员工协作群组、按顺序 `@` 多员工或 `@全体` 串行接力执行、支持 AI 自主 `@` 同事多跳协同与静默巡检、在右侧栏为本群新建目标、估算全程预算、确认岗位分工并查看交付成果、查看实时运行日志与关联任务卡片；非当前群收到数字员工新回复时展示微信风格红点与未读数量；用户消息支持右键复制 / 重新编辑 / 删除 |
| 数字员工 | 按主能力、部门、分工状态或权限筛选，编辑人设、岗位资料、技能 SOP、执行模式与权限，查看 MCP 白名单 |
| 知识库 | 维护 Markdown 资料：FTS5 全文检索、标签筛选、历史版本、批量导入（含 PDF） |
| 会议中心 | 记录会议纪要、把 `- [ ]` 待办转成任务（或自动提取）、批量导入已有纪要 |
| 额度与工具监控 | 查看工具安装路径和可用状态、运行中 AI 工具实时流量与代理/直连请求日志、额度等级、Token / 费用与消耗流水 |
| 系统设置 | 切换工作区、外观与主题皮肤/自定义壁纸、外部监控目录（Watch Folders）、定时触发器、主动工作引擎与自治参数、云端模型、回收站、开机自启、`tools.yaml`、MCP 与 Webhook 接入 |

任务围绕五个状态流转：

| 状态 | 含义 | 进入方式 |
| --- | --- | --- |
| `todo` 待办 | 等待派发 | 新建任务、审核打回、自愈重试退回、回复 AI 澄清后恢复、失败后重跑 |
| `running` 执行中 | CLI 进程或外部 AI 正在处理 | 手动派发、巡检自动派发或重启后接管外部执行 |
| `waiting_review` 待审核 | 已产出结果或等待人工拍板 | CLI 正常结束、桌面「标记完成」、MCP `complete_task` 或 `request_clarification` |
| `done` 已完成 | 审核通过或自动验收通过 | 详情页「通过」、开启 `auto_approve` 且验收通过 |
| `failed` 失败 | 执行异常、超时或手动中止 | 进程非零退出 / 超时熔断 / 验收失败（耗尽重试次数后）、`fail_task`、中止任务 |

典型流程：先在知识库 / 会议中心沉淀资料并把待办转成任务，再在任务工作台补全描述、附件、本地工作目录与高级自治设置（或直接拉起 Playbook 流水线），派发给合适的 AI 工具；执行过程中看实时日志与进度，遇 AI 提问在简报中回复继续推进，结束后由验收门禁自动完成或在产物页签人工审核。开启主动巡检与定时触发器后，系统会按周期建单并依优先级与依赖链自动接力执行。

## 技术栈

| 层 | 技术 |
| --- | --- |
| 桌面框架 | Tauri v2 |
| 前端 | React 18 · TypeScript · Vite · Tailwind CSS · lucide-react |
| 后端 | Rust · Tokio · Axum（MCP / Webhook） · rusqlite（SQLite FTS5） · notify（文件监听） · pdf-extract · reqwest |
| 数据格式 | SQLite + Markdown（YAML Frontmatter） |

## 快速开始

### 环境要求

- Node.js 18+（推荐 20+）
- Rust stable（通过 [rustup](https://rustup.rs/) 安装）
- Tauri v2 系统依赖：Windows 需要 WebView2 与 MSVC Build Tools；macOS 需要 Xcode Command Line Tools
- 至少一个可用的 AI 工具：CLI（Codex CLI / Claude Code / Antigravity CLI）用于后台自动执行，或桌面客户端（Codex Desktop / Antigravity IDE / Claude Desktop / Gemini Desktop / WorkBuddy / TRAE CN / Cursor）用于一键唤起；首次启动会生成这十个工具的预设，按需调整可执行文件路径即可

### 开发模式

```bash
git clone https://github.com/Jeas-Code/WorkSinan.git
cd WorkSinan/app
npm install
npm run tauri dev
```

### 打包构建

```bash
cd app
npm run tauri build
```

构建产物位于 `app/src-tauri/target/release/bundle/`。Windows 生成 `.msi` / `.exe`，macOS 生成 `.app` / `.dmg`。

### 一键打包并启动

仓库根目录为两个平台各提供了一个一键脚本。Windows 的 `start.bat` 与 macOS 的 `start.command` 无参数启动都会每次重新编译打包并打开最新应用，避免复用旧产物。`--rebuild`（或 `-r`，Windows 同时兼容 `/rebuild`）作为兼容参数保留。**不要用 `cargo build --release` 代替打包**——那样只编译 Rust，程序里没有前端资源，窗口会显示 `ERR_CONNECTION_REFUSED` 或白屏。

| 平台 | 入口 | 行为 |
| --- | --- | --- |
| Windows | 双击 `start.bat`，或执行 `start.bat --rebuild`（兼容 `/rebuild`） | 每次依次检查 `node`/`cargo` 与 `node_modules`、结束旧实例、执行 `npx tauri build --no-bundle` 并写入 `logs/build.log`、校验嵌入结果后启动最新的 `release/worksinan.exe` |
| macOS | 双击 `start.command`，或执行 `./start.command --rebuild` | 每次依次检查依赖与 `node_modules`、结束旧实例、执行 `npx tauri build --bundles app` 并写入 `logs/build.log`、校验后原子覆盖安装到 `/Applications`（失败时保留旧版并退回构建目录启动）再拉起最新应用 |

Windows 使用 `--no-bundle`，只更新 release 目录下的 exe，不生成安装包。macOS 生成 `.app` 并原子覆盖 `/Applications/WorkSinan.app`，构建失败时保留旧版本方便继续使用。两个脚本每次启动都会重新构建最新代码。macOS 首次双击若提示无法打开，右键选择「打开」或先执行 `chmod +x start.command`。需要生成 Windows `.msi`/`.exe` 或 macOS `.dmg` 安装包时执行 `npm run tauri build`。

Windows 安装器默认使用简体中文（WiX `zh-CN`、NSIS `SimpChinese`），配置见 `app/src-tauri/tauri.conf.json` 的 `bundle.windows`。正式分发前建议配置 Windows 代码签名证书（`tauri.conf.json` 的 `bundle.windows.certificateThumbprint` + `digestAlgorithm`，或 CI 中注入对应证书环境变量），否则 SmartScreen 会提示未知发布者；仓库中不保存任何证书。

> 自动更新说明：项目已集成 `tauri-plugin-updater`，可在「系统设置 -> 应用更新」配置更新清单端点（`endpoint`）与签名公钥（`pubkey`）并执行在线检查与安装更新；默认仓库配置中 `plugins.updater.pubkey` 与 `endpoints` 留空，未配置私有发布源时仍可通过重新下载安装包覆盖升级。

## 工作区结构

应用首次启动时会自动创建所需目录和配置文件。新安装的默认工作区为：

- Windows：`%USERPROFILE%\WorkSinan`（即 `C:\Users\<用户名>\WorkSinan`）
- macOS / Linux：`~/WorkSinan`

若检测到旧版 `WorkAssistant` 工作区或历史 `C:\Programs\WorkSinan` 目录，客户端会自动沿用旧路径，已有任务、知识与产物无需迁移；也可以随时在「系统设置」页切换工作区。

```text
WorkSinan/
├── app/                       # Tauri 客户端（React 前端 + Rust 后端）
├── config/
│   ├── tools.example.yaml       # 工具与调度配置示例（Windows）
│   ├── tools.macos.example.yaml # macOS 工具配置示例（含 .app 可执行路径写法）
│   └── mcp_stdio_bridge.js      # MCP stdio ↔ HTTP 桥接器
├── data/                      # 本地数据：knowledge/ 与 meetings/ 的 Markdown 原文、assets/<knowledge|meetings>/（导入的多媒体/PPTX/ZIP 原文件）、memories/（项目记忆卡与个人画像）、work_assistant.db、attachments/<task_id>/ 与 attachments/chat-<msg_id>/
├── outputs/                   # 任务产物，按 outputs/<task_id>/ 与 outputs/chat/<group_id>/<message_id>/ 隔离（run.log 按轮次追加）
├── trash/                     # 回收站：删除的文档与任务产物，保留原始路径供恢复
└── logs/                      # 运行日志（app.log 含巡检流水，超过 5MB 轮转为 app.log.1）
```

`data/`、`outputs/`、`logs/`、`config/tools.yaml`、`config/cloud_llm.json` 属于本地运行数据，已在 `.gitignore` 中排除。

知识库与会议文档以 Markdown 原文存放在 `data/knowledge/`、`data/meetings/`，SQLite 只做索引（含 FTS5 全文表）与元数据：两个目录均受实时文件监听，外部新增或修改 Markdown 会自动同步入库，也可手动点「重新扫描」。任务执行日志写在产物目录的 `run.log`（不进入产物清单），应用级日志与调度流水写在 `logs/app.log`。

### 从 WorkAssistant 升级

首次启动 WorkSinan 时，客户端会自动读取旧版 `WorkAssistant/client.json` 客户端配置并迁移到 `WorkSinan/client.json`，原工作区与数据库保持原位，不会丢失已有数据。

## 配置说明

首次启动会自动生成 `config/tools.yaml`，可在「系统设置」页直接编辑；字段说明参考 [config/tools.example.yaml](config/tools.example.yaml)，macOS 可参考 [config/tools.macos.example.yaml](config/tools.macos.example.yaml)。

主要配置项：

- `workspace_root`：当前工作区绝对路径，建议通过设置页「切换工作区」修改。
- `scheduler`：控制主动工作引擎行为：
  - `enabled`、`interval_seconds`（最小 10）、`max_concurrency`：主动巡检开关、轮询间隔与并发上限。
  - `auto_context_limit`：派发前通过 FTS5 自动召回相关知识库 / 会议文档条数（默认 3，0 表示关闭，最大 10）。
  - `default_timeout_seconds`：CLI 任务默认超时熔断时长（默认 1800 秒，0 表示不限）。
  - `auto_extract_meeting_todos`：会议目录新增 Markdown 纪要时是否自动提取 `- [ ]` 待办并创建任务（默认 `false`）。
- `mcp_server`：`host` 仅允许环回地址（其他地址会回退为 `127.0.0.1`）、`port` 与可选的 `webhook_token`（配置后启用 `POST /webhook/task` 自动建单鉴权，建议在设置页一键生成）。
- `tools`：每个 AI 工具的名称、模式（`cli` / `desktop`）、可执行文件、参数模板、上下文文件与额度规则。
  - 参数占位符：`{prompt}`、`{output_dir}`、`{workspace_root}`、`{context_file}`、`{task_id}`、`{title}`、`{work_dir}`；未知占位符会在保存时报错。
  - `fallback_tools`（可选）：该工具额度超限时按顺序自动降级切换的备用 CLI 工具 key 列表（如 `["claude_cli", "antigravity_cli"]`）。
  - `timeout_seconds`（可选）：覆盖 `scheduler.default_timeout_seconds`，为单个工具单独设置超时熔断秒数。
  - 额度类型：`window_limit`（5 小时请求数）、`daily_limit`（每日请求数）、`token_billing`（月度预算美元）。
  - `usage_format`：`json`（只解析结构化 JSON 事件）/ `text`（只匹配文本中的 token、cost 关键字）/ `auto` 或留空（默认，先 JSON 后文本），用于声明 token 与费用的输出格式；无法解析时流水标记为「未取到」。
  - `usage_aggregate`：`last`（默认，取最后一条累计值）/ `sum`（逐条累加，适合 Codex 等每轮输出增量的工具）。
  - 保存前会做字段级校验：`mode`、`quota.type`、阈值、可执行文件、占位符、MCP 端口与调度参数等错误会一次性汇总并标明字段路径。
- 桌面工具与 MCP 客户端无法采集本地用量，流水标记为「不适用」，不会计入「未取到用量」告警；可在监控页对额度流水做人工校准。

### 内置工具预设

首次启动生成的 `tools.yaml` 已带好以下预设，可在设置页按需改路径、调参数或删除：

| key | 名称 | 模式 | 默认行为 |
| --- | --- | --- | --- |
| `codex_cli` | Codex CLI | `cli` | `codex exec --dangerously-bypass-approvals-and-sandbox --json`，按增量累加 Token，5 小时 50 次上限，超限自动降级至 `claude_cli` / `antigravity_cli` |
| `claude_cli` | Claude Code | `cli` | `claude -p --verbose --output-format stream-json --dangerously-skip-permissions`，月度预算 100 美元 |
| `antigravity_cli` | Antigravity CLI | `cli` | `agy --output-format stream-json --dangerously-skip-permissions --add-dir {output_dir} --add-dir {workspace_root}/data -p {prompt}`，每日 200 次上限 |
| `codex_desktop` | Codex Desktop | `desktop` | `codex app <工作目录>` 唤起桌面端（未安装时打开安装包），Prompt 与附件进剪贴板 |
| `antigravity_desktop` | Antigravity IDE | `desktop` | 唤起 IDE（可带本地工作目录），Prompt 与附件进剪贴板 |
| `claude_desktop` | Claude Desktop | `desktop` | 无 CLI 参数，Prompt 与附件进剪贴板，可配合 MCP 回传进度 |
| `gemini_desktop` | Gemini Desktop | `desktop` | 无 CLI 参数，Prompt 与附件进剪贴板 |
| `workbuddy_desktop` | WorkBuddy | `desktop` | 无 CLI 参数，Prompt 与附件进剪贴板 |
| `trae_cn_desktop` | TRAE CN | `desktop` | 以本地工作目录唤起 |
| `cursor_desktop` | Cursor | `desktop` | 以本地工作目录唤起 |

> Codex 和 Claude Code 默认沿用各自的模型配置。WorkSinan 每次为快捷对话、群聊或任务启动非交互式 `agy` 时，读取 Antigravity 客户端最近保存的全局模型选择（含推理档位），临时通过 `--model` 传给 CLI 解析。已运行的进程和独立终端不受影响。显式传入 `--model` 或 `--settings` 时跳过联动。旧版 `tools.yaml` 如有固定的 `--model` 和模型名，移除这两个参数即可启用联动。

> Windows 上实测 agy 1.6.1 从 `%USERPROFILE%\.gemini\antigravity-cli\settings.json` 读取 `model`。请使用 `agy models` 列出的完整显示名（含推理档位），保留其他设置。用不带参数的 `agy` 核对启动栏。非交互模式可能省略模型名，快捷对话会明确提示该字段缺失。

> 默认 Codex 预设带 `--dangerously-bypass-approvals-and-sandbox`（同时跳过审批确认与沙箱限制，支持后台非交互执行与 MCP 调用），只在信任任务来源时使用；需要收紧时把参数改成 `-s workspace-write`。对于存量旧版 `tools.yaml`：当 Claude Code 使用 `-p`/`--print` 搭配 `--output-format stream-json` 但缺少 `--verbose` 时，运行期会自动补齐 `--verbose`；Claude Code 默认沿用本机配置模型（运行期不会强行注入 `--model`，如需通过 CC Switch 等第三方网关指定模型，可在 `tools.yaml` 的 `args_template` 中显式添加 `--model`）；当 Claude Code 或 Antigravity CLI（`agy`）处于非交互打印模式（`-p`/`--print`/`--prompt`）且未显式声明权限/沙箱策略时，运行期也会自动补齐 `--dangerously-skip-permissions`，避免无头模式下 MCP、写文件与终端工具被静默自动拒绝。桌面模式在 macOS 上既支持 `.app` 内的绝对路径，也可以只写应用名，由客户端用 `open -a` 解析。

### 用量与额度

- 额度规则写在 `tools[].quota`：`window_limit` 看 5 小时请求数、`daily_limit` 看当日请求数、`token_billing` 看月度费用（美元）。
- `warn_threshold` 默认 0.8，达到后监控页标为「接近上限」并弹一次通知；超过上限标为「已超限」，若该工具配置了 `fallback_tools` 且存在未超限的备用 CLI，派发时会自动降级切换并发送系统通知，否则拒绝派发，需手动更换工具或在监控页重置 / 校准。
- 每条流水的 `usage_source` 区分 `json` / `text`（从工具输出解析）、`manual`（人工校准）、`unavailable`（CLI 未输出可解析用量）与 `not_applicable`（桌面 / MCP 客户端）；只有 `unavailable` 计入「未取到用量」告警。

## 附件与批量导入

### 任务附件

- **入口**：新建或编辑任务时，可把文件**拖进描述框**、在描述框里**粘贴截图**（自动成为附件），或点「添加附件」选择本地文件；附件随任务一起保存，编辑任务不会丢失。
- **存储**：附件本体复制到 `data/attachments/<task_id>/`，数据库只在 `tasks.attachments` 里存清单（id、名称、相对路径、大小、类型）。同名文件自动追加 `-2`、`-3` 后缀。
- **限制**：单个文件 ≤ 50MB；预览另有上限（图片 12MB、文本 2MB），超出时提示直接到工作区附件目录查看；任务处于执行中（`running`）时不允许增删附件。
- **预览与删除**：详情页「附件」页签列出全部附件，图片直接显示、文本显示原文、其他类型提示不可预览；删除附件会同时移除磁盘文件（文件被占用时只更新清单，不阻断操作）。
- **带进 AI 客户端**：派发时附件绝对路径会写入上下文文件的「任务附件」段，其中 10MB 内的文本类与 `.docx` / `.xlsx` / `.pptx` / `.pdf` / `.zip` / `.csv` 附件会自动提取正文内联到上下文中；桌面工具派发时剪贴板写入完整纯文本（Prompt + 附件绝对路径清单），确保 `Ctrl+V` 完整带入标题、描述与上下文而不被目标客户端的文件粘贴拦截。如需向不支持读本地路径的客户端直接粘贴图片或文件本体，可点击任务卡片/详情页「复制附件」按钮（Windows 写入 `CF_HDROP` 文件本体，非 Windows 平台退化为路径文本）。

### 批量导入

知识库、会议中心、外部监控目录（Watch Folders）与 MCP `import_workspace_docs` 共用同一套导入逻辑：工具栏「导入文件」「导入目录」；待办里的关联知识库面板也有「从本地目录导入」，导入后自动勾选新文档。

| 来源格式 | 处理方式 |
| --- | --- |
| `.md` / `.markdown` | 解析已有 frontmatter，保留标题、标签与摘要，正文重写为统一格式 |
| `.txt` | 正文按原文收录（压缩连续空行），标题取文件名 |
| `.csv` | 转为 Markdown 表格（引号、逗号按 CSV 规则转义） |
| 结构化文本（`.json` / `.jsonl` / `.yaml` / `.yml` / `.toml` / `.xml` / `.log` / `.sql` / `.tsv`） | `.tsv` 转为 Markdown 表格，其余以安全围栏代码块收录并自动打上格式标签 |
| `.html` / `.htm` | 原文件归档至 `data/assets/<knowledge\|meetings>/` 并提取纯文本摘要，应用内支持沙箱实时渲染预览、源码查看或一键在系统浏览器打开原网页 |
| `.docx` | 解析 `word/document.xml`，保留段落与表格（同一行的单元格用竖线拼接） |
| `.xlsx` | 读取共享字符串与各工作表，每张表输出一张 Markdown 表格，多张表加二级标题区分 |
| `.pptx` | 原文件归档至 `data/assets/<knowledge\|meetings>/` 并按页提取幻灯片正文，正文顶部提供 `worksinan-asset://` 快捷打开原文件 |
| `.pdf` | 基于纯 Rust `pdf-extract` 提取纯文本层（支持中文 Type0 / ToUnicode CMap），带畸形异常隔离与单文件 **15 秒超时保护**；扫描件图片型、加密或超时 PDF 明确返回跳过原因 |
| `.zip` | **自动安全解压**（支持最多 3 层嵌套压缩包，自动跳过 `__MACOSX` / `.DS_Store` / `._*` 并拦截 `../` 路径遍历与加密条目），将包内每个受支持文件独立转换入库；单包支持最大 500MB、累计解压安全上限 1GB；对于历史已归档的压缩包文档，编辑器顶部提供一键「解压入库」按钮 |
| 图片 / 视频 / 音频（`.png/.jpg/.jpeg/.gif/.webp/.bmp/.svg/.avif/.ico`、`.mp4/.mov/.webm/.mkv/.avi/.m4v`、`.mp3/.wav/.m4a/.aac/.flac/.ogg`） | 原文件归档至 `data/assets/<knowledge\|meetings>/`，生成带元信息的 Markdown 卡片并通过 `worksinan-asset://` 在应用内直接预览或播放 |
| `.doc` / `.xls` / `.ppt` | 不做解析，导入结果中提示「另存为 .docx / .xlsx / .pptx 后重试」 |

- **自动去重与存量清理**：每个导入文件均记录原文件 SHA-256 哈希（`sourceHash`）并在导入前同时比对原文件哈希与规范化正文哈希，重复文件（含跨压缩包副本）自动跳过并汇总计数；知识库与会议中心顶部工具栏同时提供「去重」按钮，可扫描存量文档的重复组（兼容历史无 `sourceHash` 的附件与纯文本文档），预览后一键将冗余副本安全移入 `Trash` 并同步清理索引。
- 每个文件写入带 `title`、`tags`、`summary`、`source`、`sourceHash`、`importedAt`（归档原文件时另附 `assetPath`）的 frontmatter；文件名取文档标题，**内容不同但重名时自动加后缀，不覆盖已有文档**（外部监控目录同路径内容更新时覆写原文档并留存历史版本快照）。
- 目录会递归扫描，自动跳过 `.git`、`.svn`、`node_modules`、`target`、`dist`、`build`、`out`、`vendor`、`__pycache__`、`venv`、`virtualenv`、`site-packages`、`__MACOSX`、`.idea`、`.vscode`、`trash`、所有点开头的目录，以及包含 `pyvenv.cfg` / `CACHEDIR.TAG` 的虚拟环境与缓存目录；不支持的扩展名不占用受支持文件配额（超过 200 项时折叠汇总）。
- 保护性上限：普通文档单文件 20MB，多媒体 / `.pptx` 单文件上限 200MB，`.zip` 压缩包自动解压上限 500MB（累计解压上限 1GB、嵌套 3 层）；单次最多导入 500 个受支持文件（外部监控目录单次扫描最多 500 个文件）、递归 8 层、目录扫描最多 20,000 项、正文最多约 40 万字符（超出截断并注明）；`.xlsx` 最多提取前 20 张工作表、单表 XML 限前 8MB 解压。
- 批量导入在后台阻塞线程池异步执行（仅在写盘完成后的短事务增量索引阶段短暂持有数据库锁，且导入期间自动抑制文件监听器重复全量扫描）；界面实时展示扫描/解压/导入/索引阶段进度条、成功与跳过计数及当前文件名，支持随时「取消导入」并保留已处理文档；宽表格自动横向滚动，超长文档（> 80,000 字符）默认截取前段预览并支持一键展开全文；导入结束返回自动解压数、成功数、去重跳过数及前几条跳过原因，新文档通过 `documents-changed` 事件立即出现在列表中。

## 数据库升级

数据库通过 `PRAGMA user_version` 管理 schema 版本，应用启动时自动执行增量迁移：

- 迁移前用 SQLite 在线备份将包含已提交 WAL 数据的一致性副本保存为 `data/work_assistant.db.bak-<时间戳>`，只保留最近 3 份。
- 每个版本的迁移与版本号写入在同一事务中执行，失败会整体回滚到迁移前状态。
- 迁移失败会写入 `logs/app.log` 并弹出原生错误对话框，提示可用备份文件恢复。

当前 schema 版本为 **33**：v1 基线、v2 审核/搜索/用量字段与 `queued` 状态清理、v3 文档历史版本表、v4 任务标签（`tasks.tags` JSON 数组 + `tags` 标签注册表）、v5 任务本地工作目录（`tasks.work_dir` 与索引）、v6 任务附件（`tasks.attachments` JSON 数组，附件本体存 `data/attachments/<task_id>/`）、v7 知识库与会议纪要 FTS5 全文检索表（`documents_fts`）并自动回填历史索引、v8 任务自治闭环字段（`priority`、`depends_on`、`verify_cmd`、`auto_approve`、`max_retries`、`retry_count` 与优先级索引）、v9 定时触发器表（`triggers`）与任务人机澄清字段（`clarification_question`、`clarification_answer`）、v10 触发器关联文档（`triggers.context_doc_ids`）、v11 自我进化三表（`memory_items`、`proactive_insights`、`reflection_runs`）、v12 文档向量缓存（`doc_embeddings`）与自定义 Playbook（`custom_playbooks`）、v13 数字员工表（`digital_employees`）、聊天群组表（`chat_groups`）、群聊消息表（`chat_messages`）及任务员工/群聊来源字段（`employee_id`、`source_group_id`、`source_message_id`）、v14 聊天群组历史上下文条数（`chat_groups.context_message_limit`）、v15 外部监控目录表（`watch_folders`）与去重同步记录表（`watch_folder_records`）、v16 群聊消息附件字段（`chat_messages.attachments`，文件落盘在 `data/attachments/chat-<msg_id>/`）、v17 定时触发器绑定 Playbook 流水线字段（`triggers.playbook_id`）、v18 定时触发器指派数字员工字段（`triggers.employee_id`）、v19 长文档分段切片语义向量表（`doc_embedding_chunks`）、v20 悬浮助手与 AI 私聊持久化会话表（`quick_chat_sessions`、`quick_chat_messages`）、v21 数字员工岗位资料（`digital_employees.profile`，JSON 对象，默认 `{}`，保留原员工身份、任务引用及权限）、v22 长期目标表（`goals`，支持目标级活状态看板、每日心跳巡检、单轮最大 `@` 接力跳数与每日协作轮次预算护栏）、v23 任务审查返工护栏字段（`tasks.rework_count`、`tasks.max_reworks`，默认 2、上限 5，用于审查员自动打回返工计数与超限升级人工复核）、v24 L1/L2 业务事实治理与冲突工单三表（`fact_candidates`、`canonical_facts`、`conflict_tickets`，支持 Rust 侧确定性 `source_quote` 原文核验、自动晋升与幂等冲突去重）、v25 长期目标强绑定与里程碑事件表（`tasks.goal_id`、`tasks.milestone_id`、`goals.planning_phase`、`goals.daily_token_budget`、`goals.tokens_used_today`、`goals.last_event_wakeup_at`、`goal_milestones`、`goal_events`）、v26 长期目标高质量交付闭环字段（`goal_milestones.{owner_employee_id, reviewer_employee_id, require_review, review_task_id, baseline_artifacts}`、`goals.{stall_timeout_minutes, last_stall_alert_at, final_report_path}` 及事实三表 `goal_id` 索引，支持阶段接力负责、两阶段脚本+语义验收、权威基线跨阶段冻结、停滞看门狗与最终交付报告一键汇编）。

| 增量版本 | 内容 |
|---|---|
| v27 | 授权快照、决策、协作轮次和 Token 记账、审核会话与派发检查 |
| v28 | 事件领取时限、独立进展记录、任务状态与目标事件同步更新 |
| v29 | 计划修订、岗位分配历史与任务签收 |
| v30 | 交付要求、证据版本、终验记录 |
| v31 | 指标观测、按业务日建单、同名事实按目标隔离 |
| v32 | 设备记录、调度权、移交批次与回执。默认没有配对设备 |
| v33 | 新增 `goals.total_token_budget` 和 `goal_budget_totals` 索引。非空值为全程预算，用量汇总自 `goal_budget_entries`，旧记录保留 NULL 和原日限额 |

若工作区版本高于当前客户端支持范围，程序拒绝写入。升级前单独保留原始副本，降级时使用匹配版本在隔离目录恢复。切勿让旧应用直接打开升级后的工作区。

## MCP 与 Webhook 集成

应用启动后会开启本地 MCP Server（同端口提供 Webhook 自动建单接口）：

- Streamable HTTP：`http://127.0.0.1:18765/mcp`
- Webhook 自动建单：`POST /webhook/task`
- Webhook 远程澄清/审批：`POST /webhook/task/reply`
- 健康检查：`http://127.0.0.1:18765/health`

提供的工具（共 34 个）：

| 工具 | 说明 |
| --- | --- |
| `list_pending_tasks` | 列出待领取任务（默认 20 条，可传 `limit`） |
| `search_workspace_docs` | 检索本地知识库与会议纪要（默认 FTS5 + BM25 相关性排序；配置云端向量模型后自动升级为 FTS5 + 语义向量 RRF 混合检索，超时或异常静默回退 FTS5），支持 `doc_type`、`tag`、`updated_after`、`updated_before`、`limit`（默认 10，最大 30），返回 `searchMode`、相对路径、摘要与命中片段 |
| `read_workspace_doc` | 按相对路径读取知识库 / 会议 Markdown（只允许 `knowledge/`、`meetings/` 下的 `.md`，越权路径直接拒绝） |
| `write_workspace_doc` | 将调研结论、架构决策或排障经验写入 `data/knowledge/` Markdown 文档，自动同步 SQLite 与 FTS5 索引（绝不覆盖已有同名文档） |
| `claim_task` | 原子领取任务，返回 `claimToken` 并创建产物目录与上下文文件 |
| `report_progress` | 携带 `claim_token` 上报 5–95% 执行进度与过程说明 |
| `complete_task` | 携带 `claim_token` 回传摘要并标记完成；摘要与产物至少有一项非空 |
| `fail_task` | 携带 `claim_token` 上报失败原因并结束执行记录 |
| `create_subtask` | 在工作台拆解并创建新任务或下游依赖任务（支持设置 `priority`、`depends_on`、`verify_cmd`、`auto_approve`、`max_retries`、`auto_run`、`work_dir`、`tags`、`goal_id`、`milestone_id`，以及群聊来源与指派字段 `employee_id`、`source_group_id`、`source_message_id`）。目标任务支持 `request_id`，去重时会核对来源群组和消息。同一编号重复提交相同参数会返回原任务，未指定编号时按任务内容去重。目标的验收命令只允许在计划审批时设置 |
| `dispatch_task` | 立即把指定任务派发给本地 CLI 模式 AI 工具执行（无需等待后台巡检周期），支持指定 `tool_key` 或基于同目录/同标签/全局历史通过率与耗时自动推荐最优可用 CLI 工具，受并发上限、同工作目录并发互斥与前置依赖链约束 |
| `get_task_result` | 查询任意任务的最新状态、进度、审核备注、澄清问答、执行历史、最近运行日志、产物清单及 `RESULT.md` 交付内容，也可按 `artifact_path` 读取指定文本产物 |
| `request_clarification` | 遇需求歧义或高风险决策时携带 `claim_token` 挂起任务、释放并发位并向用户提问；用户回复后任务自动恢复 |
| `update_project_memory` | 向指定本地工作目录（`work_dir`）的长期项目记忆卡（`MEMORY.md`）追加结构化约定或排障经验，后续任务自动挂载 |
| `submit_advisor_insights` | 向司南参谋收件箱提交结构化改进建议与长期记忆提案；记忆提案默认进入待用户确认 |
| `list_workspace_docs` | 按更新时间倒序列出本地知识库与会议纪要清单，支持按类型、标签与更新时间过滤（默认 50 条，最大 200 条），适合全局浏览目录 |
| `import_workspace_docs` | 将本机指定文件或目录批量转换并导入知识库（`knowledge`）或会议中心（`meeting`），支持 `.md` / `.txt` / `.csv` / 结构化文本 / `.docx` / `.xlsx` / `.pptx` / `.pdf` / `.zip` 及图片、音视频资源 |
| `list_tasks` | 查询任意状态任务列表（`all` / `todo` / `running` / `waiting_review` / `done` / `failed` / `closed`），支持按关键词、工作目录、数字员工 ID 或 `@handle` 过滤与分页（默认 30 条，最大 200 条） |
| `post_task_review_note` | 向指定任务回写结构化审查与验证结论（追加写入 `outputs/<task_id>/REVIEW.md` 与任务审核备注）；默认 `comment_only`，任务处于 `waiting_review` 时可由具备审查/测试权限的数字员工指定 `approve` 验收通过，或指定 `reject`（自动复用 `reject_and_requeue_task` 权限校验与返工次数护栏） |
| `reject_and_requeue_task` | 审查/测试类数字员工专用打回返工接口：校验审查员身份、非只读与白名单权限，追加写入 `outputs/<task_id>/REVIEW.md`（含 `reason` 与 `fix_instructions`），在 `rework_count < max_reworks` 时递增返工计数并重置任务为 `todo`（开启 `auto_run`，可选 `auto_dispatch` 立即派发）；达到最大返工上限后自动停止打回、关闭 `auto_run` 并升级人工复核 |
| `get_app_appearance` | 读取本机 WorkSinan 当前外观配置（主题皮肤、浅色/深色模式、壁纸与透明度参数）以及 11 套可用皮肤目录 |
| `update_app_appearance` | 修改本机 WorkSinan 外观（切换主题皮肤、浅色/深色模式、一键清除自定义背景图片、调整毛玻璃/透明度）并实时热生效 |
| `web_search` | 使用 `tools.yaml` 中 `web_tools` 配置的搜索引擎（Tavily / Brave / Serper / SearXNG）检索互联网实时信息，返回结构化标题、链接与摘要 |
| `fetch_webpage` | 抓取指定公网 URL 正文并清洗 HTML 标签（内置回环/私网 IP 与 DNS 重绑定 SSRF 防护），可选自动沉淀到 `data/knowledge/web/` |
| `submit_fact_candidate` | 提交从知识库或会议纪要提取的 L2 候选业务事实；Rust 侧确定性校验 `source_quote` 是否原文命中源文档，未命中仅存 `pending`，命中且无冲突时自动晋升 L1 `canonical_facts`，异值冲突则创建幂等去重的待裁决 `conflict_tickets` |
| `list_canonical_facts` | 查询已核验晋升的 L1 规范业务事实列表（`canonical_facts`），支持按 `work_dir`、`query`、`status`、`limit` 过滤 |
| `list_conflict_tickets` | 查询业务事实冲突工单（`conflict_tickets`），默认返回 `open` 待裁决工单并按严重度排序 |
| `resolve_conflict_ticket` | 裁决待处理的事实冲突工单（`accept_new` 采纳新值并递增 L1 版本号 / `keep_old` 保留旧值 / `dismiss` 忽略） |
| `get_goal_board` | 查询长期目标的结构化看板（目标字段 `totalTokenBudget`、`totalTokensUsed`、`totalTurnsUsed` 分别为全程预算、累计 Token 和累计协作轮次，历史目标预算字段为 null，规划阶段 `planning_phase`、里程碑进度、强绑定子任务汇总、待处理事件及 oversight 中的验收项、证据和待决策事项） |
| `upsert_goal_milestones` | 为长期目标批量创建或更新阶段里程碑（`goal_milestones`），支持设置阶段负责人（`owner_employee_id`）、独立审核员（`reviewer_employee_id`）、是否开启语义复核（`require_review`，工具提交计划时默认开启）、验收标准、`verify_cmd` 与提交规划阶段（planning 或 awaiting_approval），不能自行批准或完成。执行中可用 `revision_reason` 说明依据并提交原阶段 `id`、原 `title`、`seq` 或 `owner_employee_id`，仅允许调整未建单的后续阶段，变更验收条件仍需重新审批 |
| `resolve_milestone_review` | 当前指派的独立审核员使用 `milestone_id`、`review_task_id`、本次上下文的 `review_ticket`、`reviewer_employee_id` 或 `reviewer`、`decision`（approve / reject）、`summary` 提交裁决。可选 `baseline_paths` 须指向本阶段交付任务产物目录中的非空文件。复核凭据一次有效，通用客户端不可代领独立审核任务。审核任务结束却没有有效裁决时阻塞 |
| `submit_goal_evidence` | 提交成果或运营证据。必填 `goal_id`、`objective_id`、`task_id`、`request_id`、`note`。读取任务产物目录中的约定文件，最大 50 MB。重复请求须与原内容一致 |
| `record_metric_observation` | 参数同上，提交 UTF-8 JSON 文件。如 `{"day":"2026-12-26","unit":"条","source":"去重表","complete":true,"numerator":130,"denominator":1}`。分母须为正，更正使用新的请求编号 |
| `request_goal_decision` | 传入 `goal_id` 和 `reason`，生成目标版本绑定的待决策项，同一版本相同未结问题去重 |
| `compile_goal_report` | 自动汇编长期目标各里程碑交付基线、完成子任务与 L1 权威事实，生成或刷新目标级 `FINAL_REPORT.md` 最终交付报告 |

此外，可在 `config/tools.yaml` 的 `external_mcp_servers` 中挂载外部 `http`（Streamable HTTP）或 `stdio`（本地子进程）MCP Server；连接后外部工具会自动以 `ext__<server_id>__<tool_name>` 命名空间聚合暴露给云端数字员工、悬浮助手与本地 `/mcp` 端点，并支持 `ext__<server_id>__*` 前缀通配授权。针对高频视频生产场景，仓库已提供按需挂载的多模态媒体工具链包 [`packages/worksinan-media-mcp`](packages/worksinan-media-mcp/README.md)（零外部 npm 依赖，封装 OpenAI 兼容 TTS / 生图 / 视频生成 API 适配器、`ffmpeg` 合成与 VLM 抽帧质检，并附带可供任务 `verify_cmd` 直接调用的视频抽帧验收门禁 `verify-video.js`）。

### Webhook 自动建单

在「系统设置 → 本地 MCP Server」生成 `webhook_token` 后，本地脚本、Git Hook 或 CI 工具可通过 `POST /webhook/task` 自动创建任务（未配置 `webhook_token` 时默认返回 `403`）。请求需携带配置的访问令牌（支持 Bearer 或 `X-WorkSinan-Token` 请求头），请求体支持 `title`（必填）、`description`、`assignedTool`、`autoRun`、`priority`、`dependsOn`、`workDir`、`verifyCmd`、`autoApprove`、`maxRetries`、`tags`（自动附带 `Webhook` 标签），建单成功后返回 `201 Created` 与 `taskId` 并发送桌面通知。

`claim_task` 使用带状态条件的原子更新，同一任务只会被一个客户端领取；`claimToken` 对应该次执行记录，任务重新领取后旧 token 自动失效。

服务端按客户端请求的 `protocolVersion` 完成初始化握手，除 tools 外还会响应 `resources/list`、`resources/templates/list`、`prompts/list`（均为空列表）而不是返回「未知方法」，便于 Codex 等会探测完整能力的客户端接入。

设置页「本地 MCP Server」会探测本机 Claude Desktop（含 Claude-3p）与 Antigravity 的配置文件，点「写入」即把 `worksinan` 条目合并进 `mcpServers`，原文件先备份为 `*.json.bak`；其中 Claude Desktop 只接受 stdio 命令，写入的是「node + `config/mcp_stdio_bridge.js`」桥接配置，Antigravity 则直接写 `serverUrl`。也可以只复制 JSON / CLI 命令手动接入。

桌面模式（`mode: desktop`）派发同样会创建执行记录，其 `run_id` 就是 claimToken，已写入产物目录上下文文件的「进度回传（MCP）」一节并随 prompt 复制到剪贴板。桌面 AI 可据此调用 `report_progress` 上报 5–95 的真实进度；它调用 `complete_task` 时会连同桌面占位一起释放，不会占着并发位。

仅支持 stdio 的客户端（如 Claude Desktop）可通过桥接器接入：

```json
{
  "mcpServers": {
    "worksinan": {
      "command": "node",
      "args": [
        "/absolute/path/to/WorkSinan/config/mcp_stdio_bridge.js",
        "http://127.0.0.1:18765/mcp"
      ]
    }
  }
}
```

也可以使用 CLI 注册：

```bash
claude mcp add --transport http worksinan http://127.0.0.1:18765/mcp
```

桥接器源码位于仓库 `config/mcp_stdio_bridge.js`。安装版工作区不会自动生成该文件，使用 Claude Desktop 的「一键写入」前，请先把它复制到工作区的 `config/` 目录（写入的配置会指向该路径）；也可以按上面的示例手工指定任意绝对路径。

## 数字员工选人与岗位模板

员工卡片优先显示岗位和 `@handle`，下方保留姓名、部门与技能。未填写交付物时，部分岗位会显示「交付示例」，可用于检索，不写入配置、执行上下文或推荐依据。「技能名称相同」筛选比较全部非空技能列表的名称，忽略顺序，不判断 SOP 内容是否相同，也不会合并或删除员工。

- **找人**。按经营管理与决策、市场增长与内容、销售与客户发展、财税咨询与业务交付、技术研发与实施、知识管理与组织支持筛选。未命中者归入「其他 / 未分类」。主能力优先使用手工选择，留空时按角色文字、技能名称依次推断。部门可从「部门 · 岗位」等文字推断。分工状态默认识别「待确认」「分工待补充」，手动选择优先。推断结果仅供界面显示和选人，不会写回旧员工或改变权限。
- **选人**。目录、任务指派和群成员选择支持姓名、@ 标识、部门、岗位、主能力、简介、专业与地区标签、技能名称和描述、交付物检索，空格分隔多个条件。群聊输入 `@` 加单个关键词可筛选本群启用成员，选中后插入实际 handle。建单未指定员工时，按标题和描述前 2,000 个字符与岗位、标签、交付物、技能名的本地关键词重合程度推荐最多 3 人，排除停用和分工待确认者。点击推荐与从下拉框选人效果一致，会选用员工绑定的 CLI 或可用的云端工具，并用员工默认值补齐空白的工作目录和验收命令，不会自动派发。筛选不取消已选员工。
- **复用**。新建或编辑员工时可套用销售顾问、内容运营、任务协调助手、财税交付复核助手、经营分析助手模板。模板补充空白岗位、交付要求和缺失技能，保留同名 SOP，超过 20 项时整次不应用。保存后每位员工独立维护。模板不创建新身份、不改变权限，也不接入外部业务系统。
- **授权**。新建普通员工默认工作区权限，内置预设沿用各自的权限。编辑时未提交白名单、提交空列表或仅含空白项均保留现有白名单。显式 `*` 代表权限级别允许的全部工具。云端工具按权限和白名单筛选，CLI 的实际文件访问范围还受本机工具配置影响。职责边界和人工复核要求属于模型指令，不提供强制审批。

## 项目结构

```text
start.bat / start.command          # 一键启动 / 打包脚本（Windows / macOS）
AGENTS.md                          # 人工与 AI 代理共用的开发及代码审查文档同步规范
scripts/check-docs-sync.mjs        # 跨平台代码与文档一致性门禁脚本（硬事实校验 + 变更联动）
.github/pull_request_template.md   # Pull Request 模板（含文档同步必检清单）
.githooks/pre-commit               # 本地提交前自动执行 cargo fmt 与文档硬事实校验钩子
.githooks/commit-msg               # 本地提交信息阶段校验 feat / 结构性改动是否同步更新文档
.githooks/pre-push                 # 本地推送前 Rust 格式 / Clippy / 测试与文档一致性校验钩子
app/src/
├── components/                    # 通用 UI、Markdown、ErrorBoundary、ConfirmProvider、ThemeBackdropDecor、ThemeQuickModal
│   └── doc-workbench/             # 知识库与会议共用的文档编辑器、侧栏与弹窗
├── lib/                           # Tauri invoke 封装、类型定义、useTauriEvent、theme 主题配置、wallpaperDb 壁纸存储与工具函数
│   ├── employeeDirectory.ts       # 员工分类、能力搜索、任务推荐与技能去重
│   └── employeeTemplates.ts       # 可选的岗位交付要求与 SOP
└── views/
    ├── ChatGroupsView.tsx         # 聊天群组：多数字员工 @ 接力编排、流式日志与任务卡片（内置「AI 私聊记录」模式切换）
    ├── PrivateChatsView.tsx       # AI 私聊记录：悬浮助手与 1v1 历史会话检索（按工具/员工、内容、创建日期）与续聊
    ├── goals/NewGoalModal.tsx     # 两个创建入口共用的总预算估算与阶段分工草案
    ├── goals/assignStages.ts     # 组合推荐人选与手动改派，排除执行人自审
    ├── goals/GoalOversightPanel.tsx  # 验收项、待决策和分配记录
    ├── goals/GoalProgress.tsx     # 完成度、阶段与工作单计数、预算明细
    ├── goals/goalPolicy.ts        # 预算口径与站会按钮显示条件
    ├── goals/GoalDeliveriesButton.tsx  # 交付入口、预览和打开所在文件夹
    ├── goals/deliveryFiles.ts     # 按实际产物路径匹配并分组
    ├── GoalsView.tsx              # 长期目标总览：跨群目标 KPI、活状态看板行内编辑、全程预算、旧目标日额度与一键站会
    ├── EmployeesView.tsx          # 数字员工管理：分类、岗位模板、交付要求、技能与权限
    ├── QuickCaptureApp.tsx        # 独立悬浮窗：全局快捷键唤起快记与持久化 AI 快捷对话（含历史抽屉与知识库/MCP 开关）
    ├── tasks/                     # 任务工作台、Playbook / 澄清 / 简报 / 参谋 / 统一审核收件箱（ReviewInboxModal）/ 导入导出弹窗、详情抽屉与表单字段
    ├── board/                     # 任务看板：KPI 指标、趋势图与状态环形图、多维效率矩阵、明细与耗时排行
    ├── monitor/                   # 工具探测、实时流量监控（TrafficMonitorSection）、额度卡片与消耗流水
    └── settings/                  # 外观与主题壁纸、悬浮快记快捷键、应用更新、外部监控目录、桌面应用自动化、外部 IM 推送与隧道、双机同步与快照、云端模型、主动工作引擎、定时触发器、回收站与 MCP/Webhook 接入
app/src-tauri/src/
├── commands/                      # Tauri 命令层：tasks / docs / monitor / system / autonomy / analytics / advisor / employees / chat / goals / watch_folders / facts
├── goal_engine/                   # 目标授权、预算与分工推荐（recommend.rs）、选人交接、验收、调度权及版本化 SQL
├── db/                            # SQLite 模块：migrations(v33) / tasks / documents(FTS5) / facts / runs / quota / triggers / analytics / evolution / employees / chat / goals / quick_chat / watch_folders
├── import/                        # 批量导入：目录遍历与 csv / docx / xlsx / pdf / zip / ocr / dedup 解析转 Markdown 与去重
├── mcp/                           # 本地 MCP Server & Hub（Axum）：protocol 协议握手、34 个 tools（含原生 web_search/fetch_webpage、长期目标看板/里程碑、事实治理与冲突工单及审查打回返工 reject_and_requeue_task）、client 外部 http/stdio MCP 挂载与 Webhook/IM 双向回调
├── runner/                        # 任务执行引擎：context 上下文召回与预算、process、desktop、cloud、artifacts、usage
├── advisor.rs                     # 司南参谋：规则扫描、云端复盘与洞察/记忆写入
├── appearance.rs                  # 应用外观配置：11 套主题皮肤目录、参数校验与 config/appearance.json 持久化
├── attachments.rs                 # 任务附件：落盘、文件名净化、预览读取、写系统剪贴板（CF_HDROP）
├── chat_orchestrator.rs           # 多数字员工群聊编排器：@ 解析、可控并行与同目录写锁、串行接力、Cloud LLM 批量并行派发与保序回填、后台任务进度反馈与日志流
├── cloud_llm.rs                   # OpenAI 兼容云端模型：配置脱敏、对话 / Function Calling 与向量请求
├── im_push.rs                     # 外部 IM 双向触达：飞书交互卡片 / 企微 / 钉钉 / 自定义 Webhook 通知推送与回调验签
├── quick_chat.rs                  # 悬浮助手与 AI 私聊引擎（持久化会话、按需知识库/会议纪要召回、Cloud LLM 多轮 MCP 工具调用与 CLI/桌面流式执行）
├── traffic_gateway.rs             # 本地 HTTP API 流量转发网关（SSE 流式透传、精确模型/Token/TTFT/流量解析）、原生 CLI 会话采集与 Web 端 AI 上报端点
├── traffic_monitor.rs             # AI 工具实时流量监控：本机网卡/代理/TUN 识别、CLI/桌面端/浏览器 Web 端 AI 识别、连接流量采集与反向 DNS 缓存
├── tunnel.rs                      # 内网穿透辅助：cloudflared 临时公网隧道启停与 Tailscale Funnel 探测
├── memory.rs                      # 项目长期记忆卡（MEMORY.md）与全局个人工作画像
├── task_io.rs                     # 任务 JSON / CSV / Markdown 导入导出
├── watch_folders.rs               # 外部监控目录引擎：目录探测、防抖、稳定性校验与 SHA-256 去重导入
├── workspace_sync.rs              # Windows / macOS 双机同步（Git 同步 + 冲突恢复点回退）与纯 Rust ZIP 文档及脱敏配置快照
├── config.rs                      # tools.yaml 加载、字段级校验与工作区管理
├── logging.rs                     # 应用日志写入与轮转
├── scheduler.rs                   # 主动工作引擎（定时触发器、优先级/依赖调度）与双目录文件监听
├── workspace.rs                   # Markdown 文档解析、待办提取与同步
├── lib.rs                         # Tauri 应用装配：命令注册、托盘、单实例、重启接管与共享状态
└── main.rs                        # 进程入口
```

## 质量与回归

- 发布与包分发（`.github/workflows/release.yml` & `docs/RELEASE_CHECKLIST.md`）：推送 `v*.*.*` 标签后自动构建 macOS（Apple Silicon / Intel）与 Windows（NSIS / MSI）安装包并发布 GitHub Release，同时将 `packages/worksinan-mcp`（`@jeas-code/worksinan-mcp` Stdio-to-HTTP MCP 桥接与健康检查 CLI）发布至 GitHub Packages；发布门禁会复跑前端/Rust 检查、文档一致性、依赖安全审计与桥接器测试，正式发布缺少 Tauri 更新签名密钥时会主动失败；支持在设置页开启启动自动检查更新并一键验签升级。
- CI（`.github/workflows/ci.yml`）在 **Windows 与 macOS 双平台**矩阵上执行：文档同步与硬事实一致性门禁（`scripts/check-docs-sync.mjs`）、前端依赖高危审计、ESLint、Vitest、前端构建、MCP 桥接器测试、`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`。
- 本地 Git 钩子与审查规范：执行一次 `git config core.hooksPath .githooks` 启用 `.githooks/pre-commit`（提交前自动 `cargo fmt` 并执行文档硬事实强校验）、`.githooks/commit-msg`（当提交类型为 `feat:` 或改动结构性入口文件但未同步更新文档时阻断提交，纯内部调整可在提交信息中注明 `[skip-docs]` 豁免）与 `.githooks/pre-push`（推送前复跑 `cargo fmt`、`cargo clippy`、`cargo test` 与文档一致性校验）；仓库根目录的 `AGENTS.md` 与 `.github/pull_request_template.md` 约定了面向人工与 AI 代理（含数字员工审查）的文档同步必检清单，也可随时通过 `cd app && npm run check:docs` 手动校验。
- 目标卡片测试覆盖结项和预算分离、待终验和旧日额度、站会条件、不同目录同名文件、嵌套目录定位、缺失文件与目录截断。Rust 测试验证旧目标的站会轮次限制、超过 100 张工作单后的计数和文件发现、隐藏日志与独立报告，另在 Unix 上验证跳过符号链接。
- 长期目标专项回归包含 v32 升级至 v33 保留旧额度、跨日预算、历史用量估算、跨岗选人、缺少复核人、编辑时自动匹配与保留分工、草案原子保存、审批后派工、复核中重新审批、普通群聊用量隔离、排队接力的预算检查与积压交接事件下的失败提醒。
- Rust 测试覆盖：数据库迁移（全新库 / 旧版 v0 含 `queued` / 迁移失败回滚 / v3–v24 增量迁移含 FTS5 回填、自治字段、定时触发器与 Playbook/员工绑定、自我进化、向量缓存与长文档分段切片、数字员工、群聊与群聊附件、长期目标、外部监控目录、任务审查返工护栏、L1/L2 业务事实治理与冲突工单）、FTS5 CJK 双字与中英混排 BM25 检索及增删改同步、FTS5 + 语义向量带过滤条件及长文档分段切片混合检索、数字员工技能 SOP 自进化探针与采纳落库、上下文预算截断与混合向量自动召回/历史同类成功案例（Few-Shot）召回/依赖结论/验收命令/澄清回复/项目记忆卡注入、同工作目录并发互斥校验、调度器自动规则体检与记忆治理冷却期、会议纪要双引擎结构化提炼（规则回退）、定时触发器（`daily` / `weekly` / `interval`）周期校验与到期检出、数字员工 CRUD 与 `@handle` 唯一性、群聊 `@` 顺序解析与 Function Calling 权限裁剪、外部监控目录路径隔离/SHA-256 去重/覆写留存快照、流量监控网卡/代理/TUN 路由判定与 CLI/桌面端/浏览器 Web 端 AI 匹配（含 macOS `netstat -n -v` / `lsof -F` 回退与 Windows `netstat -ano` 解析）、本地 API 转发网关（Anthropic/OpenAI/Gemini 模型提取、SSE 流式用量解析、原生 CLI 会话采集与 Web 端 Origin 白名单校验）、任务编辑保全字段、任务分页与关键词搜索（含 `%` `_` 转义）、任务标签与本地工作目录校验、任务附件与批量导入（csv / docx / xlsx / pptx / pdf / zip / 多媒体资源 / 虚拟环境跳过 / ZIP 条目解压上限 / 进度与中途取消 / 增量索引）、任务 JSON/CSV/Markdown 导入导出、桌面与 MCP 外部任务重启接管、CLI 有效交付产物校验与运行期参数兼容补齐、MCP `claim → progress → complete / fail` 闭环、审查员权限控制打回返工/最大返工护栏升级人工与全自动闭环及 Webhook 鉴权与公网隧道 MCP 鉴权校验、应用外观配置持久化与 MCP 热切换（皮肤目录、非法皮肤/明暗模式报错、切深色皮肤自动跟随、清除壁纸与恢复默认毛玻璃、事件推送）、悬浮快记 Claude CLI 自动挂载 MCP 配置与超时保留部分输出、配置字段级校验、文档路径越权防护、重命名引用同步、历史版本保留上限。
- 前端 Vitest 覆盖 `utils` 的标签解析、frontmatter 剥离、错误文本与金额格式化，`lib/api`（外观同步 Tauri 命令参数键契约回归）、`lib/chatUnread`（群聊未读红点计数、去重与已读清零）、`lib/docCache`（文档列表/正文/资源 LRU 缓存、精准失效与旧版 `worksinan-asset://` 链接规范化）、`taskFilters`、`views/chatOrder`（并行群聊消息保序锚定）、`views/chatProgress`（群聊 JSONL 兜底解析与进度状态流转）、`views/monitor/trafficUtils`（字节格式化、代理/直连徽章与多维日志筛选）、`views/tasks/helpers`、`views/tasks/autonomyHelpers`、`views/board/helpers` 的状态过滤、分页去重、依赖阻塞三态、流水线批次拓扑聚合与看板统计，以及 `TaskCard`、`PipelineBatchCard` 组件渲染回归测试。
- CSP 回归清单（发布前手动验证一次）：
  - Windows 上分别重启应用，用侧栏「悬浮助手」、设置页测试按钮、托盘菜单和已启用的全局快捷键首次唤起悬浮窗。确认输入框可用、主窗口仍响应，按 Esc 隐藏后可再次唤起。
  - 缩窄快捷对话悬浮窗，确认长日志路径和错误代码块在气泡内换行，消息区不出现横向滚动条。
  - 在 Antigravity 客户端切换模型或档位后新发起快捷对话，核对运行日志的 init.model 与客户端保存的编号一致。单测覆盖连续切换、显式参数优先、文件缺失和异常格式。
  1. 11 套主题皮肤、浅色 / 深色 / 跟随系统切换、侧栏快捷换肤弹窗以及自定义壁纸/毛玻璃参数调节正常，状态徽章、审核备注与提示条颜色可读。
  2. 知识库 / 会议全文检索（含中文双字与中英混排）能按相关性命中并显示上下文片段。
  3. Markdown 渲染（表格与宽表横向滚动、代码块、任务列表、链接、群聊紧凑排版以及 `worksinan-asset://` 多媒体预览）正常。
  4. 任务派发、日志流、产物预览（文本 / 图片）、详情抽屉最大化/还原、审核与执行历史可用。
  5. MCP 健康检查 `GET /health` 正常，`claim_task` → `complete_task`、`search_workspace_docs`、`write_workspace_doc`、`request_clarification` 等工具及 `POST /webhook/task` 鉴权闭环成功；带外部 `Origin` 的跨域请求被 403 拒绝。
  6. 重复双击启动图标时不再新开进程，而是聚焦已有窗口。
  7. 待办描述框拖入图片 / 粘贴截图 / 「添加附件」三种方式都能落库；详情页「附件」页签可预览图片与文本。
  8. 派发带图片或任意格式附件的桌面任务后，在 AI 客户端对话框 `Ctrl+V` 能完整带出标题、描述、Prompt 与附件绝对路径（不丢失文本）；点任务卡片「复制附件」可单独粘贴图片/文件本体（或退回路径文本）。
  9. 知识库与会议中心的「导入文件 / 导入目录」可批量导入 md、txt、csv、结构化文本、docx、xlsx、pptx、pdf、zip 及图片/音视频资源，导入超大混合目录时界面不卡死并实时显示进度条与当前文件，支持中途「取消导入」并保留已处理文档，宽表格可正常横向滚动浏览，导入结果提示成功数与跳过原因，同名文档不被覆盖。
  10. 设置页「一键写入」后目标客户端配置出现 `worksinan` 条目、原文件生成 `*.json.bak`；「重启服务」后状态恢复为运行中。
  11. 任务表单「历史」下拉能选到最近用过的目录，移除后不再出现，重启应用后列表仍在；工作目录旁可编辑项目长期记忆卡（`MEMORY.md`）。
  12. 关闭窗口后进程驻留托盘，托盘菜单「退出 WorkSinan」可完全退出；开启开机自启后重新登录会自动拉起。
  13. 一键拉起内置或自定义 Playbook 流水线能生成带 `depends_on` 依赖链的串联任务，上一步完成后自动解锁下一步并注入前置结论。
  14. 定时触发器支持「立即试跑」并按 `{date}` 替换生成待办；AI 发起澄清提问后，在司南主动简报或任务卡片回复可恢复执行。
  15. 数字员工页可增删改人设、技能与权限级别；聊天群组中 `@` 多位数字员工可按顺序串行接力执行，后台任务支持实时进度反馈并在完成后自动原地更新消息卡片。手动中止回复后可在 2 秒内结束子进程并释放同目录写锁，随后再次发送消息能正常执行；右键用户消息可复制内容、重新编辑（替换原消息并重新触发相关员工）或删除消息及其回复。
  16. 外部监控目录可探测或添加本地外部文件夹，新增文档自动去重入库，同路径修改后覆写并保留文档历史版本。
  17. 通过 MCP `get_app_appearance` 能读到与界面一致的当前皮肤/明暗模式/毛玻璃参数；`update_app_appearance` 切换皮肤或传 `clear_wallpaper: true` 后，正在运行的主窗口无需重启即时换肤并弹出提示，自定义背景图被清除，`config/appearance.json` 同步落盘；传入非法皮肤或明暗模式返回明确错误。

  18. 验证员工能力和部门交叉筛选、手工分类覆盖、交付物替代示例、同名技能列表提示、模板保留个人 SOP、普通编辑保留受限白名单、群成员筛选保留勾选及群聊按技能补全真实 handle。点击任务推荐后，检查执行工具是否随员工切换、工作目录和验收命令是否仅在空白时补齐，并确认任务未自动派发。
  19. 关闭 WorkBuddy 等桌面工具后进入「额度与工具监控」，点击「刷新探测」并等待至少两轮流量自动刷新。已安装的工具仍能被识别，关闭的工具保持关闭，Windows 下无终端弹出。

  20. 分别从目标总览和群聊新建，检查轻量任务与含批量案例的财税指南估值不同。手动调整预算和负责人，核对群组范围、复核缺岗提示、审批后的首单与跨日累计。检查旧目标仍显示原日预算，主动切换后核对累计用量和重新审批。长期目标创建后，验证审批对话框、三类验收项、证据版本、回复决策、审核退回与终验拒绝提示。暂停和继续后核对派工情况。不能从群聊或目标编辑器直接标记完成。
  21. 用预算未耗尽的已完成目标核对绿色完成度 100% 和单列的预算使用率。检查总览、群聊、简报中已完成和暂停目标均无站会按钮。分别从「查看交付成果」、看板文件名和阶段基线打开预览，切换报告和不同工作单文件，核对「打开所在文件夹」定位、文件缺失提示和无产物空态。

目标回归见 `app/src-tauri/src/mcp/tools/tests/l4.rs`。使用隔离工作区覆盖独立复核、返工与重复裁决、指标修订、逾期补查、关闭告警后继续建单、退回审批后停止派工、预算、归属、暂停和双库交接。正式验收另见 `docs/RELEASE_CHECKLIST.md`。

自动回归覆盖员工分类、跨字段搜索、待确认与禁用排除、推荐和技能去重（`employeeDirectory.test.ts`），以及 v20 升级保留身份与权限、岗位资料读写、白名单保留和上下文注入（Rust `db::` 测试）。

## 数据与隐私

查看交付成果时，在本机枚举该目标关联工作单的产物目录，读取已生成的目标报告并按选择预览文件。产物列表和非空交付文件检查会跳过目录内的符号链接。看板文字只用于匹配文件列表，无法通过其中的路径打开任意文件。预览不会发起站会、请求模型或新增持久化副本。工作单文件显示的是磁盘当前内容，历史证据版本仍以「执行授权与验收」的记录为准。

目标授权和计划版本、决策、用量、交接与观测记录保存在当前 SQLite 库。提交证据会在 `outputs/goals/<目标 ID>/evidence/<版本 ID>/` 保存文件副本，删除目标不会清理已有产物目录。复核上下文带单次本地凭据，请勿转发上下文或原始执行日志。使用云端模型时，交接资料、任务上下文和审核内容可能发送给已配置的服务。当前新增的调度权记录不会主动连接其他设备。

员工岗位资料保存在本机 SQLite 的 `digital_employees.profile`。目录搜索与任务选人推荐在本地进行，不增加网络请求。已填写的交付物与职责边界会随员工上下文提供给所选执行工具或云端模型，请勿填写密钥或不必要的客户信息。

Antigravity 联动只读本机 `~/.gemini/antigravity/antigravity_state.pbtxt`，仅使用顶层 `last_selected_agent_model` 的 `MODEL_PLACEHOLDER_M` 加数字编号，不改写客户端或 CLI 配置。文件不可读、字段缺失或格式不匹配时沿用 CLI 默认设置。编号能否解析取决于本机 agy 版本。

新建目标的预算和岗位推荐在本机完成，只读取表单、群组、员工资料、任务统计与目标用量流水，不会为推荐请求模型或读取客户文档。保存后目标、预算和阶段分工写入工作区 SQLite，批准后的任务仍按所选工具的配置执行。

任务、文档、日志与产物都保存在本地工作区。应用日志超过 5MB 后自动轮转并保留最近三份历史文件，避免长期运行无限增长。Git 双机同步与离线「文档与脱敏配置快照」默认自动排除 `config/cloud_llm.json`、敏感密钥文件与 `work_assistant.db` 并对 `tools.yaml` 脱敏，同步前自动保存本地恢复点以便冲突时一键回退；外部 IM 原生回调（`/webhook/im/{feishu,dingtalk,wecom}`）默认强制鉴权并校验 ±300 秒时间戳窗口防重放，未配置密钥时禁止开启 Cloudflare 公网隧道，并支持在设置页一键撤销全部外部回调凭据。MCP Server 与 Webhook 接口仅监听环回地址，并强制将通配 / 局域网地址回退为 `127.0.0.1`；Webhook 默认关闭，开启后通过常量时间比对 `webhook_token` 鉴权；配置公网回调地址后，同端口 MCP 也强制使用该 Token 鉴权；带 `Origin` 头的跨域请求只接受 `127.0.0.1` / `localhost` / `[::1]`，其他来源一律 403，避免本机任意网页或公网隧道直接调用任务接口。外部监控目录以只读方式读取受支持的明文文档并强制禁止与工作区重叠，不修改源目录文件也不接触加密聊天库。流量监控的底层连接视图仅在本地读取操作系统连接表、网卡、代理配置与本机 DNS 缓存，不抓包；可选启用的本地 API 转发网关仅监听本机回环地址（默认 `127.0.0.1:18766`），直接透传客户端认证头、绝不落盘 API Key（配置文件 `config/traffic_gateway.json` 仅保存路由地址与端口），原生会话采集仅以只读方式解析本机 CLI 会话日志中的模型与 Token 字段，Web 端采集端点（`/ingest/web`）仅接受本机与白名单 AI 站点 Origin 的请求元数据（不含对话内容或 Cookie），所有实时请求日志仅保留在应用内存中并支持随时清空，不会上传任何外部服务。界面偏好与状态（主题皮肤、毛玻璃参数、任务分组方式、最近使用的工作目录、群聊未读红点记录）只写入本机 `localStorage`，其中外观配置（皮肤、明暗模式、毛玻璃与模糊参数）会额外镜像到本机 `config/appearance.json`（已加入 `.gitignore`，不含任何图片数据），仅供本机 MCP 工具 `get_app_appearance` / `update_app_appearance` 读取与热切换；自定义背景图片仅保存在本机 `IndexedDB`（失败时回退 `localStorage`），不上传外部服务；「一键写入 MCP 配置」只改本机客户端的配置文件，并先备份原文件。云端大模型是可选项：仅在设置页填写服务地址与密钥后，复盘、向量索引与 `cloud_llm` 模式数字员工对话才会把对应文本发往该地址；密钥写在 `config/cloud_llm.json`（Unix 上权限 0600），且该文件已被 git 忽略。

## 许可证

[MIT](LICENSE) © 2026 Jeas-Code
