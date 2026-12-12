# 项目概览与日常约定

本项目是 Tauri v2 桌面应用 **RelWatch**（前端 Vue 3 + TypeScript + Vite，后端 Rust + SQLite）。

- **包管理器**：统一使用 `pnpm`（见 `package.json` 的 `packageManager`），不要使用 `npm` / `npx`。
- **目录边界**：前端在根目录 `src/`，Rust 工程在 `src-tauri/`（执行 `cargo` 命令需进入 `src-tauri/`）。
- **前后端类型绑定**：`src/bindings.ts` 由 `tauri-specta` 自动生成，**不要手改**。修改 Rust 侧 Tauri command、event 或导出类型后，必须运行 `(cd src-tauri && cargo test export_typescript_bindings)` 重新生成并一并提交。
- **不要本地直跑 `tauri build`**：`src-tauri/tauri.conf.json` 开启了 `bundle.createUpdaterArtifacts: true`，本地缺少签名私钥环境变量会直接构建失败；打包与更新产物验证走 CI Draft Release。
- **CI 门禁提醒**：除类型、Lint、单测、Clippy 和 `bindings.ts` 同步检查外，CI 还包含前后端覆盖率门槛（前端见 `vitest.config.ts`，后端 `cargo llvm-cov --fail-under-lines 70`）。

# 工作流

- **Commit**：未经用户明确要求，不要自行 `git commit` 或 `git push`。准备提交时，先加载 `.pi/skills/commit/SKILL.md` 并按其中流程执行。
- **Release**：准备发布新版本时，先加载 `.pi/skills/release/SKILL.md` 并按其中流程执行。

# 术语约定

用户提到的以下术语**默认指 RelWatch 应用自身的功能**，除非明确说明，否则不要和外部 Agent 工具（如 pi 自身的 subagent、worktree 等）混淆：

- **Agent 工作区**：RelWatch 右侧内置聊天面板，支持拖入监控源/版本、`@` 选 Skill、通过 RPC 与本地 pi 常驻进程交互。
  - 前端：`src/components/AgentWorkspace.vue` 及 `src/components/agent/`
  - 后端：`src-tauri/src/agent/`、`src-tauri/src/agent_rpc/`、`src-tauri/src/agent_session.rs`、`src-tauri/src/commands/agent.rs`、`src-tauri/src/services/agent_service.rs`、`src-tauri/src/db/agent.rs`
  - 本地数据：Windows 在 `%APPDATA%\RelWatch\`，Linux 在 `$XDG_DATA_HOME/RelWatch/`（含 `database.db` 的 `agent_runs` 表，以及会话文件 `agent-sessions/ws-<session_key>.jsonl`）。
- **外部 Agent 本地控制接口**：主进程内嵌的 Named Pipe / Unix Domain Socket 控制面（默认关闭，支持 `off` / `read_only` / `read_write` 热切换），供外部 AI Agent 通过伴生命令行工具 `relwatch-cli` 调用并实时同步桌面 UI。
  - 后端与共享协议：`src-tauri/src/local_api/`、`src-tauri/crates/relwatch-ipc/`
  - 伴生 CLI 与 Skill：`src-tauri/crates/relwatch-cli/`、`src-tauri/crates/relwatch-cli/SKILL.md`
  - 运行期发现文件：`%APPDATA%\RelWatch\ipc.json`（Linux 为 `$XDG_DATA_HOME/RelWatch/ipc.json`，含 `pid`、`endpoint`、会话随机 `token` 与 `protocol_version`）。

排查问题时，优先查看 RelWatch 源码与上述本地数据目录。

# 时区约定

排查日志、数据库和会话记录时，先确认时间基准，避免跨时区误判先后顺序：

- **UTC**：
  - 会话文件 `agent-sessions/ws-<session_key>.jsonl` 中各事件的 `timestamp`（带 `Z`）
  - SQLite 各业务表时间戳（`agent_runs`、`logs`、`sources`、`releases`、`ai_usage.created_at`）与降级日志 `logs/fallback.log`（均用 `Utc::now().to_rfc3339()`）
  - 大多数外部平台 API 返回的发布时间（如 GitHub、YouTube）
- **本地时间（系统时区）**：
  - 文件系统修改时间（`stat` / `ls -l` / `dir`）与终端 `date` 输出
  - 按自然日统计的 `day` 字段（`usage` / `ai_usage` 表）、会话 Markdown 导出时间及备份文件名时间戳

# 注释规范

优先通过清晰的命名和代码结构表达意图；仅在存在非显而易见的约束、边界条件、历史坑点或架构权衡时写注释说明**为什么**，不解释代码**做了什么**，也不把注释当作开发笔记。
