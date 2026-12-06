---
name: release
description: 完整版本发布流程，覆盖提交审查、版本号更新、CHANGELOG 编写、本地验证、打 tag 推送、CI 轮询、Release Note 同步和正式发布。适用于 relwatch 项目发布新版本。
---

# Release 工作流

## 前置条件

- 在项目根目录执行，命令默认运行于 **Git Bash**（Windows 下如切到 PowerShell，注意路径与环境变量语法差异）。
- `gh` CLI 已登录，Git 配置正常。
- 本流程包含**两道人工确认门**（Step 4 确认 CHANGELOG、Step 9 确认 Release Note），每一道确认门在用户明确表态前必须停下等待。

## 流程概览

```text
Step 1  → 检查发布前状态
Step 2  → 审查待发布的提交
Step 3  → 确定版本号并更新版本文件
Step 4  → 更新 CHANGELOG.md（第一道确认门）
Step 5  → 本地完整验证
Step 6  → 提交版本变更与 CHANGELOG
Step 7  → 打 tag 前终检并推送
Step 8  → 等待 CI 并校验 Draft Release 产物
Step 9  → 编写 Release Note（第二道确认门）
Step 10 → 同步更新 Draft Release 与 latest.json
Step 11 → 正式发布与线上检查
Step 12 → 回滚指南（仅异常时使用）
```

---

## Step 1：检查发布前状态

确认当前在 `main` 分支、工作区干净、本地与远端同步，且 `gh` 已登录：

```bash
test "$(git branch --show-current)" = "main" || { echo "❌ 不在 main 分支"; exit 1; }
test -z "$(git status --porcelain)" || { echo "❌ 工作区不干净"; exit 1; }

git fetch origin main --tags
git status -sb
gh auth status

latest=$(git tag --sort=-v:refname | head -1)
echo "上一个 tag: $latest"
```

如果 `git status -sb` 显示本地落后于 `origin/main`，先拉取合并后再继续。同时记下 `<旧版本>`（去掉 `v` 前缀，如 `1.23.0`）。

---

## Step 2：审查待发布的提交

在提交版本变更之前先审查本次发布范围内的提交，避免后续整理历史时混入 release bump commit：

```bash
latest=$(git tag --sort=-v:refname | head -1)
git log --oneline "$latest"..HEAD
echo "---"
git log --format='%h %s%n%b' "$latest"..HEAD
echo "---"
git diff --stat "$latest"..HEAD
```

检查要点：

- 提交信息是否符合 Conventional Commits（`feat:` / `fix:` / `refactor:` / `chore:` / `docs:` / `style:`），有无明显归类偏差。
- 是否夹带调试代码、WIP 提交或敏感信息。
- 是否有零碎的同类提交需要合并。

如需修正历史，仅在相关提交**尚未推送到 `origin/main`** 时执行交互式 rebase：

```bash
git rebase -i "$latest"
```

常用动作：`reword`（改提交信息）、`squash` / `fixup`（合并提交）、`drop`（丢弃提交）。若这些提交已在远端 `main` 上，不要直接改写历史，直接在后续 CHANGELOG 与 Release Note 阶段整理表述即可。

---

## Step 3：确定版本号并更新版本文件

### 3.1 确定新版本号

结合 Step 2 的变更内容，按 SemVer 规则确定 `<新版本>`：

- **PATCH**（如 `1.23.0` → `1.23.1`）：缺陷修复、小幅调整。
- **MINOR**（如 `1.23.0` → `1.24.0`）：向后兼容的新功能。
- **MAJOR**（如 `1.23.0` → `2.0.0`）：破坏性变更。

### 3.2 同步版本文件

更新以下三处版本号为 `<新版本>`：

1. `package.json` — `"version": "<新版本>"`
2. `src-tauri/Cargo.toml` — `version = "<新版本>"`
3. `src-tauri/tauri.conf.json` — `"version": "<新版本>"`

如果本次发布同时调整了前端依赖，顺手同步 pnpm 锁文件：

```bash
pnpm install --lockfile-only
```

用与 CI 相同的脚本校验三处版本号一致：

```bash
node scripts/check-version.mjs
```

---

## Step 4：更新 `CHANGELOG.md`（第一道确认门）

`CHANGELOG.md` 是本次发布的唯一内容数据源，后续 Release Note 直接从中提取并按展示格式整理，不另起炉灶。

### 4.1 编写规范

格式遵循 [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/)，每条末尾附短 commit hash，如 ``(`4c7bc62`)``。

**按用户感知归类，不要机械照抄 commit 前缀**：前缀体现开发者意图，而 CHANGELOG 分区要体现用户看到的变化（例如 `refactor` 带来了可见新行为应归 `### Added`，`chore` 修了用户可见缺陷应归 `### Fixed`）。

**依赖升级的分区规则**（以是否有安全公告为判据，不看前缀）：

| 情形 | 分区 | 写法 |
|---|---|---|
| 对应 CVE / RUSTSEC / GHSA 安全公告 | `### Security` | 独立成条，写明依赖版本与公告编号（如 `h2` → 0.4.19，RUSTSEC-2026-0258） |
| 无公告，但修复了用户可见行为缺陷 | `### Fixed` | 独立成条，说明修好了什么问题 |
| 无公告的例行版本升级（patch / minor） | `### Changed` | 合并成一条，不逐个列举版本号（如「依赖升级（`vue`、`vite` 等 patch / minor 版本）」） |

遇到不确定的依赖变更，先查 `cargo audit`、`.cargo/audit.toml` 或 GitHub Advisory 数据库确认是否有公告编号；同一类变更沿用历史版本既有分区。

**详略原则（面向「决定是否升级的用户」，控单条精简、不限总条数）**：

每写一条先问一句：**删掉这段描述，用户还能判断要不要升级吗？** 能，就删。

- **一条一句讲结论**：说明新增了什么或修好了什么，句号收尾。
- **只写结果，不写实现**：函数名、参数、模块名、内部机制（如线程池、超时策略）留在 commit message，不写进 CHANGELOG。
- **不写根因分析与对比**：避免「因为……所以……」「原实现……改为……」结构。
- **不做影响面盘点与测试罗列**：不逐个列出受影响入口、测试用例名或后续计划。
- **参考长度**：单条以 40–60 字（约一行）为宜；超过 100 字往往是在讲实现，应回头精简。涉及用户必须采取行动的安全更新（如凭据泄露、需改配置）可适当写清影响与操作，不受字数束缚。

改写示例：

| 过长（夹带实现与根因，286 字） | 精简（只讲用户感知的结果，28 字） |
|---|---|
| 点托盘「退出」卡死：`RunEvent::Exit` 回调里用 `block_on` 等 pi 收尾……改为有界收尾（3s 硬上限，清理 future 交线程池 + `recv_timeout`）……超时留痕落 `logs/fallback.log`。 | 修复点托盘「退出」后应用卡死无响应、只能强制结束进程的问题。 |

### 4.2 写入新版本条目并自检

1. 将整理好的内容写入新版本区块 `## [<新版本>] - <YYYY-MM-DD>`，保持 `## [Unreleased]` 标题存在且内容为空。
2. 更新文件底部对比链接：
   - `[Unreleased]: https://github.com/hhelibeb/relwatch/compare/v<新版本>...HEAD`
   - 新增 `[<新版本>]: https://github.com/hhelibeb/relwatch/compare/v<旧版本>...v<新版本>`
3. 运行长度自检脚本（辅助提示工具，不阻断流程；条数和总字数不设上限，仅标记超过 150 字的非安全条目供复核）：

```bash
node scripts/check-changelog-length.mjs <新版本>
```

### 4.3 原样展示并等待确认（不可跳过）

将刚写入的 `## [<新版本>]` 完整内容**原样展示**给用户，然后停止操作，等待用户明确表态。

- 只有用户对当前展示的 CHANGELOG 内容明确认可（如「可以」「没问题」），才能进入 Step 5。
- 此前确认过版本号或发布流程，**不构成**对 CHANGELOG 内容的确认。
- 若用户提出修改意见，改完后重新原样展示并再次等待确认。

---

## Step 5：本地完整验证

以下检查项与 `commit` skill 的提交前门禁保持一致，全部通过后才能继续：

```bash
(
  set -euo pipefail
  pnpm exec vue-tsc --noEmit
  pnpm exec tsc --noEmit
  pnpm exec vitest run
  pnpm run lint
  bash scripts/check-bindings.sh
)

(
  set -euo pipefail
  cd src-tauri
  cargo check
  cargo test
  cargo clippy -- -D warnings
)
```

> **关于打包验证**：不要在本地直接运行 `pnpm run tauri build`。项目启用了 `bundle.createUpdaterArtifacts: true`，Tauri CLI 构建时强制要求签名私钥环境变量（`TAURI_SIGNING_PRIVATE_KEY` 与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`，`.env` 文件无效），缺失会直接失败。更新产物（`.sig` 和 `latest.json`）统一在 Step 8 通过 CI 产出的 Draft Release 验证。

---

## Step 6：提交版本变更与 CHANGELOG

Step 5 执行 `cargo check` 后会自动更新 `src-tauri/Cargo.lock` 中的包版本，必须一并暂存：

```bash
git add package.json src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/tauri.conf.json CHANGELOG.md

# 若本次修改了前端依赖，一并暂存 pnpm-lock.yaml
git diff --name-only | grep -qx 'pnpm-lock.yaml' && git add pnpm-lock.yaml || true

git commit -m "chore: bump version to v<新版本>"
```

版本文件与 CHANGELOG 合并在同一个 commit 中，后续 tag 打在该 commit 上。

---

## Step 7：打 tag 前终检并推送

### 7.1 最终检查

```bash
test -z "$(git status --porcelain)" || { echo "❌ 工作区不干净"; exit 1; }
test "$(git branch --show-current)" = "main" || { echo "❌ 不在 main 分支"; exit 1; }
node scripts/check-version.mjs || { echo "❌ 版本号不一致"; exit 1; }

echo "最近 3 个 commit:"
git log --oneline -3
echo "本次变更统计:"
git diff --stat "v<旧版本>..HEAD"
```

### 7.2 打 tag 并精确推送

只推送 `main` 和本次新建的 annotated tag，**不要使用 `--tags`**（避免把本地遗留或测试 tag 一并推上去）：

```bash
git tag -a "v<新版本>" -m "v<新版本>"
git push origin main "v<新版本>"
```

---

## Step 8：等待 CI 并校验 Draft Release 产物

### 8.1 轮询全部 CI

必须同时确认 `main` 分支门禁（`CI`、`Lint`、`Secret Scan`、`Dependency Audit`）和 tag 触发的 `Release` workflow 全部成功，**务必传入 tag 参数**：

```bash
./scripts/poll-ci.sh "v<新版本>"
```

脚本会自动从 `.github/workflows/*.yml` 解析需要监控的 `main` workflow，并按当前 commit SHA 过滤，将 `skipped` 视为未通过。如需手动排查，可运行：

```bash
gh run list --branch main --commit "$(git rev-parse HEAD)" --json name,status,conclusion,headSha
gh run list --limit 20 --json name,status,conclusion,headBranch | grep "v<新版本>"
```

### 8.2 校验 Draft Release 与 `latest.json`

`Release` workflow 通过 `tauri-action` 会自动创建 Draft Release。先检查元信息与资产列表：

```bash
gh api repos/hhelibeb/relwatch/releases --paginate \
  --jq '.[] | select(.tag_name=="v<新版本>") | {id, tag_name, draft, name, assets: [.assets[].name]}'
```

确认以下全部满足：

- `draft` 为 `true`，`tag_name` 为 `v<新版本>`。
- 资产齐全（共 7 个文件）：`latest.json`，以及 `RelWatch_<新版本>_x64-setup.exe`、`RelWatch_<新版本>_amd64.AppImage`、`RelWatch_<新版本>_amd64.deb` 各自本体与同名 `.sig` 签名文件。缺少 `.sig` 或 `latest.json` 说明 CI 签名密钥未生效，不得发布。

接着下载 `latest.json`，校验 Windows 与 Linux 的全部 5 个平台键均存在（`tauri-action` 上传 `latest.json` 是非原子的读改写，Windows 与 Ubuntu 两个 matrix job 并发时可能后写覆盖先写，导致另一平台用户收不到更新）：

```bash
(
  D=$(mktemp -d) && cd "$D"
  gh release download "v<新版本>" --repo hhelibeb/relwatch -p 'latest.json' --clobber
  node -e "
    const fs = require('fs');
    const j = JSON.parse(fs.readFileSync('latest.json', 'utf8').replace(/^\uFEFF/, ''));
    const keys = Object.keys(j.platforms || {});
    const required = ['windows-x86_64', 'windows-x86_64-nsis', 'linux-x86_64', 'linux-x86_64-appimage', 'linux-x86_64-deb'];
    const missing = required.filter((k) => !keys.includes(k));
    if (missing.length) { console.error('❌ latest.json 缺少平台:', missing.join(', ')); process.exit(1); }
    console.log('✅ platforms 完整:', keys.join(', '));
  "
)
```

如果断言报缺平台，直接用 release 上已存在的安装包与 `.sig` 补齐并覆盖上传，然后重跑上面的断言：

```bash
(
  VERSION="<新版本>"
  D=$(mktemp -d) && cd "$D"
  gh release download "v$VERSION" --repo hhelibeb/relwatch -p 'latest.json' -p '*.sig'

  VERSION="$VERSION" node -e '
    const fs = require("fs");
    const { execSync } = require("child_process");
    const v = process.env.VERSION;
    const j = JSON.parse(fs.readFileSync("latest.json", "utf8").replace(/^\uFEFF/, ""));
    j.platforms = j.platforms || {};
    const assets = JSON.parse(execSync(`gh release view v${v} --repo hhelibeb/relwatch --json assets`).toString()).assets;
    const map = {
      "windows-x86_64": "_x64-setup.exe",
      "windows-x86_64-nsis": "_x64-setup.exe",
      "linux-x86_64": "_amd64.AppImage",
      "linux-x86_64-appimage": "_amd64.AppImage",
      "linux-x86_64-deb": "_amd64.deb",
    };
    for (const [platform, suffix] of Object.entries(map)) {
      if (j.platforms[platform]) continue;
      const name = `RelWatch_${v}${suffix}`;
      const asset = assets.find((a) => a.name === name);
      const sigFile = `${name}.sig`;
      if (!asset) { console.error(`❌ 缺少安装包: ${name}`); process.exit(1); }
      if (!fs.existsSync(sigFile)) { console.error(`❌ 缺少签名: ${sigFile}`); process.exit(1); }
      j.platforms[platform] = {
        signature: fs.readFileSync(sigFile, "utf8").trim(),
        url: asset.url || asset.browser_download_url,
      };
    }
    fs.writeFileSync("latest.json", JSON.stringify(j, null, 2));
    console.log("已补全 platforms:", Object.keys(j.platforms).join(", "));
  '

  gh release upload "v$VERSION" latest.json --repo hhelibeb/relwatch --clobber
)
```

---

## Step 9：编写 Release Note（第二道确认门）

### 9.1 提取并格式化

先提取 `CHANGELOG.md` 中对应版本的原始条目：

```bash
awk '/^## \['"<新版本>"'\]/{flag=1; next} /^## \[/{flag=0} flag' CHANGELOG.md > /tmp/changelog-raw.md
cat /tmp/changelog-raw.md
```

按以下分类映射和**固定顺序**整理成中文 Release Note（没有内容的分区省略）：

| 顺序 | CHANGELOG 分区 | Release Note 标题 |
|---|---|---|
| 1 | `### Added` | 🚀 新功能 |
| 2 | `### Changed` | 🔧 改进 |
| 3 | `### Fixed` | 🐛 Bug 修复 |
| 4 | `### Security` | 🔒 安全更新 |
| 5 | `### Removed` | 🗑️ 移除 |
| 6 | `### Deprecated` | ⏳ 即将弃用 |
| 7 | `### Docs` / `### Style` | 💄 样式/文档优化 |

详略原则沿用 Step 4.1，同时补充以下展示规则：

- **肯定式表达**：新功能与改进写用户能做什么、看到什么（如「图片查看器支持旋转，按 R 键即可旋转」），避免「不再……」「不必……」；否定式留给 Bug 修复；明确移除的功能直接说明。
- **内部修复合并**：如果某个修复或调整解决的是**本次 release 内**新功能刚引入的问题，不单列到 Bug 修复，把其短 hash 附加到对应新功能条目末尾。
- **同类合并与过滤**：同一功能的多个提交合并为一条，所有短 hash 附在句末，如 ``(`feat123`, `fix456`)``；纯 housekeeping 提交（版本 bump、纯测试、CI 配置）不写入。
- **继承短 hash**：直接沿用 CHANGELOG 中的短 hash，必要时对照 `git log --oneline v<旧版本>..v<新版本>` 核对（不要用 `v<新版本>..HEAD`）。

### 9.2 落盘并等待确认

将 Release Note 写入 `.rpiv/artifacts/release-notes/v<新版本>.md`（注意分区顺序严格与上表一致）：

```bash
mkdir -p .rpiv/artifacts/release-notes
cat > ".rpiv/artifacts/release-notes/v<新版本>.md" << 'EOF'
🚀 新功能

- ... (`hash`)

🔧 改进

- ... (`hash`)

🐛 Bug 修复

- ... (`hash`)
EOF

cat ".rpiv/artifacts/release-notes/v<新版本>.md"
```

将文件实际内容**原样展示**给用户（不要凭记忆另写一份摘要，避免展示稿与落盘稿分叉），然后停止操作，等待用户确认：

- 若用户提出修改意见，更新落盘文件后重新原样展示并等待。
- 若用户明确表示可以按当前内容发布（如「可以发布」「按这个发」），直接连续执行 Step 10 和 Step 11，不再重复追问。

---

## Step 10：同步更新 Draft Release 与 `latest.json`

用户确认 Release Note 后，**两条远端链路必须同时更新并回读校验**。若事后再次修订 Release Note，同样需要重跑 10.1 和 10.2。

### 10.1 更新 GitHub Draft Release body 并校验

```bash
gh release edit "v<新版本>" \
  --draft \
  --notes-file ".rpiv/artifacts/release-notes/v<新版本>.md"

gh api repos/hhelibeb/relwatch/releases --paginate \
  --jq '.[] | select(.tag_name=="v<新版本>") | .body' > /tmp/gh-body.txt

node -e "
  const fs = require('fs');
  const src = fs.readFileSync('.rpiv/artifacts/release-notes/v<新版本>.md', 'utf8').trim();
  const gh = fs.readFileSync('/tmp/gh-body.txt', 'utf8').trim();
  console.log('源文件:', src.length, '| GitHub body:', gh.length, src === gh ? '✅ 一致' : '❌ 不一致');
  process.exit(src === gh ? 0 : 1);
"
```

### 10.2 回写 `latest.json` 的 `notes` 字段并校验

应用内「查看 Release 说明」弹窗读取的是 `latest.json` 的 `notes` 字段。CI 默认写入的是 `release.yml` 中的占位文本「请查看附件下载对应平台的安装包。」，`gh release edit` 不会自动同步该字段，因此必须读旧改新回写（绝不凭空重建，避免丢失 `platforms` 和签名）：

```bash
(
  ROOT="$(pwd)"
  NOTES_FILE="$ROOT/.rpiv/artifacts/release-notes/v<新版本>.md"
  D=$(mktemp -d) && cd "$D"

  # 脱离仓库目录后，gh release 命令必须显式带 --repo
  gh release download "v<新版本>" --repo hhelibeb/relwatch -p 'latest.json'

  NOTES_FILE="$NOTES_FILE" node -e '
    const fs = require("fs");
    const notes = fs.readFileSync(process.env.NOTES_FILE, "utf8").trim();
    const j = JSON.parse(fs.readFileSync("latest.json", "utf8").replace(/^\uFEFF/, ""));
    j.notes = notes;
    fs.writeFileSync("latest.json", JSON.stringify(j, null, 2));
    console.log("version:", j.version, "| platforms:", Object.keys(j.platforms).length, "| notes 首行:", notes.split("\n")[0]);
  '

  gh release upload "v<新版本>" latest.json --repo hhelibeb/relwatch --clobber

  # 回读远端 latest.json，验证三方一致
  gh release download "v<新版本>" --repo hhelibeb/relwatch -p 'latest.json' --clobber
  NOTES_FILE="$NOTES_FILE" node -e '
    const fs = require("fs");
    const src = fs.readFileSync(process.env.NOTES_FILE, "utf8").trim();
    const j = JSON.parse(fs.readFileSync("latest.json", "utf8").replace(/^\uFEFF/, ""));
    const ok = j.notes === src && Object.keys(j.platforms || {}).length >= 5;
    console.log("源文件:", src.length, "| latest.json notes:", j.notes.length, "| platforms:", Object.keys(j.platforms || {}).length, ok ? "✅ 一致" : "❌ 异常");
    process.exit(ok ? 0 : 1);
  '
)
```

---

## Step 11：正式发布与线上检查

将 Draft Release 转为正式发布。发布前应用内「检查更新」仍指向旧版 `latest.json`（显示已是最新），发布后 `releases/latest/download/latest.json` 会立即切换至新版本。

```bash
gh release edit "v<新版本>" --draft=false

gh release view "v<新版本>"
gh release view "v<新版本>" --json assets --jq '.assets[].name'
git tag -n "v<新版本>"
```

最后从线上直链复验 `latest.json`，确认版本号、平台数量和 `notes` 均已生效：

```bash
curl -sL https://github.com/hhelibeb/relwatch/releases/latest/download/latest.json \
  | node -e "
    let s = '';
    process.stdin.on('data', (d) => (s += d)).on('end', () => {
      const j = JSON.parse(s.replace(/^\uFEFF/, ''));
      if (!j.notes || j.notes.includes('请查看附件下载')) {
        console.error('❌ notes 仍是占位文本，补跑 Step 10.2');
        process.exit(1);
      }
      console.log('✅ 发布生效 | version:', j.version, '| platforms:', Object.keys(j.platforms).length, '| notes 首行:', j.notes.split('\n')[0]);
    });
  "
```

---

## Step 12：回滚指南（仅异常时使用）

### 场景一：尚未发布（仍是 Draft），需要重打 tag

```bash
git push origin :refs/tags/"v<新版本>"
git tag -d "v<新版本>"
gh release delete "v<新版本>" --yes
```

修正提交后，重新执行 Step 7 推送 tag。注意：`tauri-action` 运行过程中可能留下 `untagged-*` 轻量 tag，重打前检查并按需清理。

### 场景二：已正式发布但发现严重问题

按严重程度决定将 Release 改为 Pre-release 或直接删除：

```bash
gh release delete "v<新版本>" --yes

# 如需一并撤回 tag
git push origin :refs/tags/"v<新版本>"
git tag -d "v<新版本>"
```

### 场景三：`CHANGELOG.md` 需要修正

- **Step 6 提交后、Step 7 推送前**：直接修改 `CHANGELOG.md`，执行 `git add CHANGELOG.md && git commit --amend`。
- **Step 7 推送后、Step 11 正式发布前**：需要同步更新仓库内 CHANGELOG 时，按场景一撤回 tag 后重打；若仅需修正 Release Note 文案，可修改落盘文件后重跑 Step 10。
