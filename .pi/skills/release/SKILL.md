---
name: release
description: RelWatch 版本发布完整流程，覆盖提交审查、版本同步、CHANGELOG 编写、本地验证、打 tag 推送、CI 与产物校验、Release Note 同步及正式发布。
---

# Release 工作流

## 前置条件

- 在项目根目录通过 **Git Bash** 执行下方命令（Windows 下如切到 PowerShell，需自行调整路径、环境变量与管道语法）。
- `gh` CLI 已登录，Git 远端与身份配置正常。
- 流程包含**两处人工确认节点**：
  - **Step 4**：确认 `CHANGELOG.md` 后，再继续执行 Step 5–9。
  - **Step 9**：确认 Release Note 后，连续执行 Step 10–11 完成发布，不再反复追问。

## 流程概览

```text
Step 1  → 检查分支、工作区与远端状态
Step 2  → 审查本次发布的提交历史
Step 3  → 确定版本号并同步版本文件
Step 4  → 更新 CHANGELOG.md（需用户确认）
Step 5  → 本地完整验证
Step 6  → 提交版本变更与 CHANGELOG
Step 7  → 打 tag 前终检并推送
Step 8  → 轮询 CI 并校验 Draft Release 产物
Step 9  → 编写 Release Note（需用户确认）
Step 10 → 同步更新 Draft Release 与 latest.json
Step 11 → 正式发布与线上校验
Step 12 → 回滚指南（仅异常时使用）
```

---

## Step 1：检查发布前状态

确认当前位于 `main` 分支、工作区干净、本地与远端同步，且 `gh` 登录有效：

```bash
test "$(git branch --show-current)" = "main" || { echo "❌ 不在 main 分支"; exit 1; }
test -z "$(git status --porcelain)" || { echo "❌ 工作区不干净"; exit 1; }

git fetch origin main --tags
git status -sb
gh auth status

latest=$(git tag --sort=-v:refname | head -1)
echo "上一个 tag: $latest"
```

如果本地落后于 `origin/main`，先拉取合并后再继续。记下 `<旧版本>`（去掉 `v` 前缀，如 `1.23.0`）。

---

## Step 2：审查待发布的提交

在提交版本号变更前先检查本次发布范围内的提交，避免后续整理历史时混入 bump commit：

```bash
latest=$(git tag --sort=-v:refname | head -1)
git log --oneline "$latest"..HEAD
echo "---"
git log --format='%h %s%n%b' "$latest"..HEAD
echo "---"
git diff --stat "$latest"..HEAD
```

检查以下内容：

- 提交信息是否符合 Conventional Commits（`feat:` / `fix:` / `perf:` / `refactor:` / `chore:` / `docs:` / `style:`），归类是否准确。
- 是否夹带调试代码、WIP 提交或敏感/个人数据。
- 是否有零碎的同类提交需要整理合并。

如需修改历史，仅在提交**尚未推送到 `origin/main`** 时使用 `git rebase -i "$latest"`（常用 `reword` / `squash` / `fixup` / `drop`）。已推送到远端 `main` 的提交不要改写历史，直接在 CHANGELOG 和 Release Note 阶段整理表述。

---

## Step 3：确定版本号并更新版本文件

### 3.1 确定新版本号

按 SemVer 规则根据 Step 2 的变更范围确定 `<新版本>`：

- **PATCH**（如 `1.23.0` → `1.23.1`）：缺陷修复、小幅调整。
- **MINOR**（如 `1.23.0` → `1.24.0`）：向后兼容的新功能。
- **MAJOR**（如 `1.23.0` → `2.0.0`）：破坏性变更。

### 3.2 同步版本文件

将以下五处的版本号统一改为 `<新版本>`：

1. `package.json` — `"version": "<新版本>"`
2. `src-tauri/Cargo.toml` — `version = "<新版本>"`
3. `src-tauri/tauri.conf.json` — `"version": "<新版本>"`
4. `src-tauri/crates/relwatch-ipc/Cargo.toml` — `version = "<新版本>"`
5. `src-tauri/crates/relwatch-cli/Cargo.toml` — `version = "<新版本>"`

如果本次发布同时改动了前端依赖，顺手同步锁文件：

```bash
pnpm install --lockfile-only
```

运行与 CI 相同的脚本校验全部版本清单一致：

```bash
node scripts/check-version.mjs
```

---

## Step 4：更新 `CHANGELOG.md`（需用户确认）

`CHANGELOG.md` 是本次发布的单一内容来源，后续 Release Note 直接从这里提取并按展示格式整理。

### 4.1 编写规范

格式遵循 [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/)，每条末尾附短 commit hash，如 ``(`4c7bc62`)``。

**按用户感知归类，不机械照搬 commit 前缀**：`refactor` 带来可见新行为时归 `### Added`，`chore` 修复用户可见问题时归 `### Fixed`。反之，`feat` 若只是对**已有功能的扩展或增强**（如单选扩为多选、放宽限制），应归入 `### Changed` 且只写本次增量变化，不要把原本就存在的能力一并写成新增；同一新功能内部自带的配套交互属于该功能本身，直接并入该功能条目，不另拆一条 `### Added`。

**依赖升级归类规则**（以是否有安全公告为准）：

| 情形 | 分区 | 写法 |
|---|---|---|
| 对应 CVE / RUSTSEC / GHSA 安全公告 | `### Security` | 独立成条，注明版本与公告编号（如 `h2` → 0.4.19，RUSTSEC-2026-0258） |
| 无公告，但修复了用户可见缺陷 | `### Fixed` | 独立成条，说明修复的问题 |
| 无公告的例行版本升级（patch / minor） | `### Changed` | 合并成一条，不逐一列版本号（如「依赖升级（`vue`、`vite` 等 patch / minor 版本）」） |

不确定的依赖变更，可查 `cargo audit`、`src-tauri/.cargo/audit.toml` 或 GitHub Advisory 数据库确认；同类变更沿用历史版本分区。

**写法原则（面向正在决定是否升级的用户）**：

写完一条后可以反问一句：**删掉这段细节，用户还能判断是否需要升级吗？** 如果能，就删。

- **一句话讲结论**：只写新增了什么或修好了什么，句号收尾。
- **只写结果，不写实现**：函数名、参数、内部模块或机制细节留在 commit message，不写进 CHANGELOG。
- **不写根因分析与新旧对比**：避免「因为……所以……」「将原实现改为……」等表述。
- **不罗列测试或后续计划**：不列具体入口清单、单测名或待办项。
- **长度参考**：单条 40–60 字（约一行）较合适；超过 100 字通常带入了实现细节，应再精简。需要用户手工介入的安全更新不受字数限制。

示例对比：

| 过长（夹带实现细节） | 精简（直述用户感知的结果） |
|---|---|
| 点托盘「退出」卡死：`RunEvent::Exit` 回调里用 `block_on` 等 pi 收尾……改为有界收尾（3s 硬上限，清理 future 交线程池 + `recv_timeout`）……超时留痕落 `logs/fallback.log`。 | 修复点托盘「退出」后应用卡死无响应、只能强制结束进程的问题。 |

### 4.2 写入条目并做长度检查

1. 新增区块 `## [<新版本>] - <YYYY-MM-DD>`，保持顶部 `## [Unreleased]` 标题存在且内容为空。
2. 更新文件底部的对比链接：
   - `[Unreleased]: https://github.com/hhelibeb/relwatch/compare/v<新版本>...HEAD`
   - 新增 `[<新版本>]: https://github.com/hhelibeb/relwatch/compare/v<旧版本>...v<新版本>`
3. 运行长度自检脚本（仅做提示，不阻断流程；会标出超过 150 字的非安全条目供复核）：

```bash
node scripts/check-changelog-length.mjs <新版本>
```

### 4.3 原样展示并等待确认

将写入的 `## [<新版本>]` 区块**原样展示**给用户，然后停下等待回复：

- 只有用户明确确认当前 CHANGELOG 内容（如「可以」「没问题」），才能进入 Step 5。
- 此前同意版本号或发起发布，不代表已确认 CHANGELOG 内容。
- 如用户提出修改意见，改完后再次原样展示并等待确认。

---

## Step 5：本地完整验证

运行与 `commit` skill 共用的统一验证脚本，全部通过后才能继续：

```bash
bash scripts/verify.sh
```

脚本会依次执行前端类型检查与构建（`pnpm run build`）、前端单测（`pnpm test`）、前端 Lint（`pnpm run lint`）、`bindings.ts` 同步校验、Rust `cargo check` / `cargo test` / `cargo clippy -- -D warnings`。

> - **不要在本地跑 `pnpm run tauri build`**：项目开启了 `bundle.createUpdaterArtifacts: true`，缺少签名私钥环境变量会直接构建失败；打包与更新产物（`.sig`、`latest.json`）在 Step 8 通过 CI Draft Release 验证。
> - CI 还会额外校验覆盖率门槛（前端 `vitest.config.ts`，后端 `cargo llvm-cov --fail-under-lines 70`）。

---

## Step 6：提交版本变更与 CHANGELOG

Step 5 执行 `cargo check` 后会自动更新 `src-tauri/Cargo.lock` 的包版本，需一并暂存：

```bash
git add package.json src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/tauri.conf.json \
  src-tauri/crates/relwatch-ipc/Cargo.toml src-tauri/crates/relwatch-cli/Cargo.toml CHANGELOG.md

# 若本次修改了前端依赖，一并暂存 pnpm-lock.yaml
git diff --name-only | grep -qx 'pnpm-lock.yaml' && git add pnpm-lock.yaml || true

git commit -m "chore: bump version to v<新版本>"
```

版本文件与 `CHANGELOG.md` 合并在同一个 commit 中，后续 tag 打在这个 commit 上。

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

### 7.2 打 annotated tag 并精确推送

只推送 `main` 与本次新建的 tag，**不要使用 `--tags`**（避免把本地遗留或测试 tag 误推上去）：

```bash
git tag -a "v<新版本>" -m "v<新版本>"
git push origin main "v<新版本>"
```

---

## Step 8：轮询 CI 并校验 Draft Release 产物

### 8.1 等待全部 CI 通过

同时等待 `main` 分支门禁（`CI`、`Lint`、`Secret Scan`、`Dependency Audit`）和 tag 触发的 `Release` workflow 全部绿灯，**务必传入 tag 参数**：

```bash
./scripts/poll-ci.sh "v<新版本>"
```

脚本会自动从 `.github/workflows/*.yml` 解析 `push: main` 门禁名单，按当前 commit SHA 过滤，并将 `skipped` 视为未通过。手动排查可用：

```bash
gh run list --branch main --commit "$(git rev-parse HEAD)" --json name,status,conclusion,headSha
gh run list --limit 20 --json name,status,conclusion,headBranch,headSha | grep "v<新版本>"
```

### 8.2 校验 Draft Release 与 `latest.json`

`Release` workflow 会通过 `tauri-action` 自动创建 Draft Release。先检查元信息与附件列表：

```bash
gh api repos/hhelibeb/relwatch/releases --paginate \
  --jq '.[] | select(.tag_name=="v<新版本>") | {id, tag_name, draft, name, assets: [.assets[].name]}'
```

确认以下两项全部满足：

- `draft` 为 `true`，`tag_name` 为 `v<新版本>`。
- 共 7 个附件齐全：`latest.json`，以及 `RelWatch_<新版本>_x64-setup.exe`、`RelWatch_<新版本>_amd64.AppImage`、`RelWatch_<新版本>_amd64.deb` 各自本体与同名 `.sig` 文件。缺少 `.sig` 或 `latest.json` 说明 CI 签名密钥未生效，禁止继续发布。

接着下载 `latest.json`，校验 Windows 与 Linux 共 5 个平台键均存在（`tauri-action` 更新 `latest.json` 是非原子的读改写，双平台 matrix job 并发结束时偶发后写覆盖先写）：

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

如提示缺平台，直接利用 Release 上已有的安装包与 `.sig` 补齐后重新上传，再重跑上面的校验：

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

## Step 9：编写 Release Note（需用户确认）

### 9.1 从 CHANGELOG 提取并整理

先提取对应版本的原始条目：

```bash
awk '/^## \['"<新版本>"'\]/{flag=1; next} /^## \[/{flag=0} flag' CHANGELOG.md > /tmp/changelog-raw.md
cat /tmp/changelog-raw.md
```

按以下映射与**固定顺序**整理为中文 Release Note（无内容的分区直接省略）：

| 顺序 | CHANGELOG 分区 | Release Note 标题 |
|---|---|---|
| 1 | `### Added` | 🚀 新功能 |
| 2 | `### Changed` | 🔧 改进 |
| 3 | `### Fixed` | 🐛 Bug 修复 |
| 4 | `### Security` | 🔒 安全更新 |
| 5 | `### Removed` | 🗑️ 移除 |
| 6 | `### Deprecated` | ⏳ 即将弃用 |
| 7 | `### Docs` / `### Style` | 💄 样式/文档优化 |

延续 Step 4.1 的精简原则，补充几条展示规范：

- **肯定式表达**：新功能与改进直接写用户能做什么、看到什么（如「图片查看器支持旋转，按 R 键即可旋转」），少用「不再……」「不必……」；否定式留给 Bug 修复；明确移除的功能直接说明。
- **合并内部修复**：修复的是**本次 release 内**新功能刚引入的问题时，不单列到 Bug 修复，把其短 hash 合并到对应新功能末尾。
- **合并同类项与过滤杂项**：同一功能的多个提交合并为一条并列出全部短 hash，如 ``(`feat123`, `fix456`)``；纯版本 bump、测试、CI 配置等 housekeeping 提交不写入。
- **核对短 hash**：沿用 CHANGELOG 中的短 hash，必要时对照 `git log --oneline v<旧版本>..v<新版本>` 复核（不要查 `v<新版本>..HEAD`）。

### 9.2 落盘并等待确认

写入 `.rpiv/artifacts/release-notes/v<新版本>.md`：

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

将文件实际内容**原样展示**给用户（不要另写摘要，避免展示稿与落盘文件不一致），然后停下等待确认：

- 如有修改意见，更新文件后再次原样展示并等待。
- 用户明确确认发布（如「可以发布」「按这个发」）后，连续执行 Step 10 和 Step 11。

---

## Step 10：同步更新 Draft Release 与 `latest.json`

Release Note 确认后，**GitHub Release 正文**和 **`latest.json` 的 `notes` 字段**必须同步更新并回读校验。事后若再修改文案，也需重跑 10.1 和 10.2。

### 10.1 更新 GitHub Draft Release body 并校验

```bash
gh release edit "v<新版本>" \
  --draft \
  --notes-file ".rpiv/artifacts/release-notes/v<新版本>.md"

gh api repos/hhelibeb/relwatch/releases --paginate \
  --jq '.[] | select(.tag_name=="v<新版本>") | .body' > /tmp/gh-body.txt

node -e "
  const fs = require('fs');
  const norm = (s) => s.replace(/\r\n/g, '\n').trim();
  const src = norm(fs.readFileSync('.rpiv/artifacts/release-notes/v<新版本>.md', 'utf8'));
  const gh = norm(fs.readFileSync('/tmp/gh-body.txt', 'utf8'));
  console.log('源文件:', src.length, '| GitHub body:', gh.length, src === gh ? '✅ 一致' : '❌ 不一致');
  process.exit(src === gh ? 0 : 1);
"
```

### 10.2 回写 `latest.json` 的 `notes` 字段并校验

应用内「查看 Release 说明」弹窗读取 `latest.json` 的 `notes` 字段。CI 默认填入的是 `.github/workflows/release.yml` 中的占位文本「请查看附件下载对应平台的安装包。」（两处需保持同步），`gh release edit` 不会自动更新该文件，必须读旧改新回写（不要凭空重写，以免丢失 `platforms` 和签名）：

```bash
(
  ROOT="$(pwd)"
  NOTES_FILE="$ROOT/.rpiv/artifacts/release-notes/v<新版本>.md"
  D=$(mktemp -d) && cd "$D"

  # 离开仓库目录后，gh release 命令必须显式指定 --repo
  gh release download "v<新版本>" --repo hhelibeb/relwatch -p 'latest.json'

  NOTES_FILE="$NOTES_FILE" node -e '
    const fs = require("fs");
    const notes = fs.readFileSync(process.env.NOTES_FILE, "utf8").replace(/\r\n/g, "\n").trim();
    const j = JSON.parse(fs.readFileSync("latest.json", "utf8").replace(/^\uFEFF/, ""));
    j.notes = notes;
    fs.writeFileSync("latest.json", JSON.stringify(j, null, 2));
    console.log("version:", j.version, "| platforms:", Object.keys(j.platforms).length, "| notes 首行:", notes.split("\n")[0]);
  '

  gh release upload "v<新版本>" latest.json --repo hhelibeb/relwatch --clobber

  # 回读远端 latest.json，验证与本地稿一致且平台完整
  gh release download "v<新版本>" --repo hhelibeb/relwatch -p 'latest.json' --clobber
  NOTES_FILE="$NOTES_FILE" node -e '
    const fs = require("fs");
    const src = fs.readFileSync(process.env.NOTES_FILE, "utf8").replace(/\r\n/g, "\n").trim();
    const j = JSON.parse(fs.readFileSync("latest.json", "utf8").replace(/^\uFEFF/, ""));
    const ok = j.notes === src && Object.keys(j.platforms || {}).length >= 5;
    console.log("源文件:", src.length, "| latest.json notes:", j.notes.length, "| platforms:", Object.keys(j.platforms || {}).length, ok ? "✅ 一致" : "❌ 异常");
    process.exit(ok ? 0 : 1);
  '
)
```

---

## Step 11：正式发布与线上校验

将 Draft Release 转为正式发布。发布后 `releases/latest/download/latest.json` 会切换到新版本，应用内「检查更新」即刻可见：

```bash
gh release edit "v<新版本>" --draft=false

gh release view "v<新版本>"
gh release view "v<新版本>" --json assets --jq '.assets[].name'
git tag -n "v<新版本>"
```

从线上直链复验 `latest.json`，确认版本号、平台数量和 `notes` 均已生效（占位文本检测与 `.github/workflows/release.yml` 的 `releaseBody` 保持同步）：

```bash
VERSION="<新版本>" curl -sL https://github.com/hhelibeb/relwatch/releases/latest/download/latest.json \
  | VERSION="<新版本>" node -e "
    let s = '';
    process.stdin.on('data', (d) => (s += d)).on('end', () => {
      const expected = process.env.VERSION;
      const j = JSON.parse(s.replace(/^\uFEFF/, ''));
      if (j.version !== expected) {
        console.error('❌ 线上版本不匹配，期望:', expected, '实际:', j.version);
        process.exit(1);
      }
      if (!j.notes || j.notes.includes('请查看附件下载')) {
        console.error('❌ notes 仍是占位文本，补跑 Step 10.2');
        process.exit(1);
      }
      console.log('✅ 发布生效 | version:', j.version, '| platforms:', Object.keys(j.platforms).length, '| notes 首行:', j.notes.split('\n')[0]);
    });
  "
```

### 11.2 确认 WinGet 自动发版

正式发布（`release: types: [released]`）会自动触发 `.github/workflows/winget.yml`，通过 `vedantmgoyal9/winget-releaser` 向 `microsoft/winget-pkgs` 提交 `hhelibeb.RelWatch` 的版本更新 PR（前提：已完成首次上架并在仓库 Secrets 中配置了含 `public_repo` 与 `workflow` 权限的 Classic PAT `WINGET_TOKEN`，其中 `workflow` 权限用于 `komac sync-fork` 同步上游 `.github/workflows/` 变更；未配置时会优雅跳过）。

可查看本次触发状态，或在补配 Secret 后手动补跑：

```bash
gh run list --workflow winget.yml --limit 3
# 如需手动补提指定版本：
# gh workflow run winget.yml -f release_tag="v<新版本>"
```

---

## Step 12：回滚指南（仅异常时使用）

### 场景一：尚未发布（仍是 Draft），需要重打 tag

**先删 Draft Release，再删 tag**（先删 tag 可能导致 Draft Release 变成 `untagged-*` 而无法按 tag 名删除）：

```bash
gh release delete "v<新版本>" --yes
git push origin :refs/tags/"v<新版本>"
git tag -d "v<新版本>"
```

若 `gh release delete` 提示找不到（例如已变成 `untagged-*`），先用 Step 8.2 的 `gh api` 查出 release `id`，再调用 `gh api -X DELETE repos/hhelibeb/relwatch/releases/<id>` 清理。修正提交后重跑 Step 7 推送 tag。

### 场景二：已正式发布但发现严重问题

视严重程度将 Release 改为 Pre-release 或直接删除：

```bash
gh release delete "v<新版本>" --yes

# 如需一并撤回 tag
git push origin :refs/tags/"v<新版本>"
git tag -d "v<新版本>"
```

### 场景三：`CHANGELOG.md` 需要修正

- **Step 6 提交后、Step 7 推送前**：直接修改 `CHANGELOG.md`，执行 `git add CHANGELOG.md && git commit --amend`。
- **Step 7 推送后、Step 11 发布前**：需同步修正仓库内 `CHANGELOG.md` 时，按场景一撤回后重打 tag；若只改 Release Note 文案，修改落盘文件后重跑 Step 10 即可。
