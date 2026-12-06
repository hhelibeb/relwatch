---
name: commit
description: 分析工作区的已暂存与未暂存改动，运行完整提交前检查，按逻辑拆分并生成结构清晰的 git commit。当用户明确要求提交、编写 commit message 或归档当前改动时使用。
---

# Commit 工作流

本流程用于将 RelWatch 仓库的改动整理为一个或多个原子化的 git commit。

## 1. 梳理当前改动

先收集工作区状态与近期提交风格：

```bash
git status --short
git diff HEAD --stat --ignore-submodules=all
git log --pretty=%s -n 20
```

- 结合当前对话上下文与 diff 理解本次改动的目标和边界。
- 涉及逻辑、条件或配置修改时，即使改动行数很少，也要通过 `git diff <path>` 核对具体内容，避免单凭文件名猜错意图。
- 判断这些改动应合并为单个 commit，还是按关注点拆成多个 commit（例如不同功能、功能与无关 bug 修复、或代码改动与文档调整分开）。

## 2. 运行提交前检查

创建 commit 前，必须运行统一验证脚本并确保全部通过：

```bash
bash scripts/verify.sh
```

脚本依次执行以下 7 项检查（统一使用 `pnpm`，Rust 命令在 `src-tauri/` 内执行）：

1. **前端类型检查与构建**：`pnpm run build`（`vue-tsc --noEmit && vite build`）
2. **前端测试**：`pnpm test`（`vitest run`）
3. **前端 Lint**：`pnpm run lint`
4. **bindings.ts 同步校验**：`bash scripts/check-bindings.sh`
   - 该脚本为只读校验，不会修改工作区文件。若提示 `src/bindings.ts` 过期，先执行 `(cd src-tauri && cargo test export_typescript_bindings)` 重新生成，再将 `src/bindings.ts` 纳入本次提交并重跑验证。
5. **Rust 编译**：`(cd src-tauri && cargo check)`
6. **Rust 测试**：`(cd src-tauri && cargo test)`
7. **Rust Clippy**：`(cd src-tauri && cargo clippy -- -D warnings)`

注意事项：

- **任一项失败就立即停止**，向用户报告失败步骤和错误信息，修复后再提交，不得以“后续再修”跳过。
- **不要运行 `tauri build`**：`bundle.createUpdaterArtifacts` 为 `true`，本地缺少签名私钥会直接失败；打包验证统一走 CI Draft Release。
- CI 还会校验前后端覆盖率门槛（前端 `vitest.config.ts`，后端 `cargo llvm-cov --fail-under-lines 70`）；若本次大幅新增未测试代码，提前补齐测试。

## 3. 隐私自查与规划 Commit

在起草方案前，对照 `git diff HEAD` 检查是否混入敏感或个人数据：

- API key、Token、凭据、本机绝对路径、内网 IP/主机名
- 个人痕迹数据（浏览历史、订阅列表、收藏/书签、播放/阅读记录等）

确认无误后，按逻辑分组并起草 commit message：

- **风格统一**：遵循本仓的 Conventional Commits 约定（`feat` / `fix` / `perf` / `refactor` / `style` / `docs` / `chore` / `test`，按模块加 `(scope)`，如 `fix(agent): ...`、`feat(ui): ...`），参考 `git log` 保持一致的中文简明表述。
- **直击重点**：标题说明改了什么或解决了什么问题；复杂改动在正文中补充原因与背景。
- **署名规范**：仅使用用户本人的 git 身份，**不添加** `Co-Authored-By` 行。

## 4. 向用户确认方案

在真正执行 `git add` / `git commit` 之前，先向用户展示完整方案并等待确认：

- 列出每个计划创建的 commit 及其包含的文件清单
- 展示每个 commit 对应的 commit message
- 说明总计几个 commit、涉及多少文件，询问是否按此提交（或需要调整分组/文案、查看详细 diff）

## 5. 确认后执行并回报

获得用户明确同意后执行提交：

- 使用 `git add <file1> <file2> ...` 显式暂存目标文件，**禁止使用 `git add -A` 或 `git add .`**，避免误提交未跟踪文件或无关改动。
- 按确认的分组和 message 依次创建 commit。
- 执行 `git log --oneline --stat -n <N>`（`<N>` 为刚创建的 commit 数），向用户展示提交结果与变更统计。
