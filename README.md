<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="RelWatch Logo" width="88" height="88" />

# RelWatch

**多源更新监控、AI 解读与事件自动化桌面端**

汇聚 GitHub、Hugging Face、YouTube 与 B 站更新，自动生成摘要与翻译，并可联动本地 Agent 将“发现更新”直接转化为自动化执行。

[![Release](https://img.shields.io/github/v/release/hhelibeb/relwatch?style=flat-square&color=3b82f6)](https://github.com/hhelibeb/relwatch/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/hhelibeb/relwatch/ci.yml?branch=main&label=CI&style=flat-square)](https://github.com/hhelibeb/relwatch/actions/workflows/ci.yml)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux-64748b?style=flat-square)
[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-red.svg?style=flat-square)](LICENSE)

[下载安装](#安装) · [核心特性](#核心特性) · [本地开发](#本地开发) · [更新日志](CHANGELOG.md)

<br />

<img src="images/screenshot_agent.webp" alt="RelWatch 版本列表与 Agent 工作区" width="100%" />

</div>

---

## 核心特性

### 1. 多源聚合与高效阅读

- **多平台监控**：支持 **GitHub Releases**（含预发布过滤）、**Hugging Face 组织模型**、**YouTube 频道**（RSS / Data API v3）与 **B 站 UP 主**（WBI 签名与 Cookie 一键登录）。
- **多视图与检索**：支持简单、聚合与日历热力图三种视图；内置实时检索、长正文深度搜索、六色旗标分组与批量已读操作。
- **流畅阅读体验**：虚拟滚动长列表、详情页 Markdown 与代码块高亮、内置图片查看器（缩放/旋转）以及键盘快捷导航（`j`/`k`、`Ctrl+F`）。

<p align="center">
  <img src="images/screenshot.webp" alt="RelWatch 多源版本列表与 AI 摘要" width="82%" />
</p>

### 2. AI 摘要与全文翻译

- **自动摘要**：轮询发现新内容时自动生成精炼摘要；翻译前本地判语，减少无效请求。
- **三视图无缝切换**：支持摘要、译文、原文自由切换，兼容任意 OpenAI 格式 API，内置模型、Prompt 配置与 Token 用量统计。

### 3. 事件自动化 & 本地 Agent 工作区

- **事件自动化**：基于“发现新内容 / 摘要完成”等事件配置规则，内置去重、冷却、新鲜度与每日上限护栏，并支持规则试跑预览。
- **本地 Agent 工作区（可选）**：右侧内置聊天面板（当前支持 [pi](https://github.com/earendil-works/pi)），支持拖入或 `[[` 引用监控源/版本、`@` 组合调用多个 Skill，让 Agent 直接完成解读、整理或本地升级等任务。
- **外部 AI Agent 本地控制接口（可选）**：可在「设置 → 常规」按需开启只读或读写本地控制面（Named Pipe / Unix Socket + 会话令牌校验），供外部 Agent 通过轻量伴生工具 `relwatch-cli`（及配套 [SKILL.md](src-tauri/crates/relwatch-cli/SKILL.md)）查询与管理监控源/版本，并自动同步桌面界面。

<p align="center">
  <img src="images/screenshot_automation.webp" alt="RelWatch 事件自动化规则" width="82%" />
</p>

### 4. 桌面体验与安全设计

- **轻量常驻**：系统托盘后台轮询、桌面通知、开机自启、应用内签名自动更新、数据库一键备份与恢复。
- **个性化外观**：提供浅色 / 深色 / 暖纸三套主题，支持中英文双语与界面字号缩放。
- **本地安全边界**：GitHub Token 与 API Key 经系统凭据库加密保存；内置外链协议白名单与二次确认、下载与网络请求 SSRF / DNS 重绑定防护。

---

## 安装

### Windows（WinGet）

```powershell
winget install hhelibeb.RelWatch
```

### 手动下载

前往 [GitHub Releases](https://github.com/hhelibeb/relwatch/releases/latest) 下载对应平台的安装包：

- **Windows**：`RelWatch_<version>_x64-setup.exe`（NSIS 安装包）
- **Linux**：`RelWatch_<version>_amd64.AppImage` / `RelWatch_<version>_amd64.deb`

安装后在「监控源」中添加需要追踪的仓库、组织、频道或 UP 主即可；后续版本可直接在应用内检查更新，或通过 `winget upgrade hhelibeb.RelWatch` 升级。

---

## 本地开发

> 技术栈：**Tauri v2** · **Rust** · **Vue 3** · **TypeScript** · **SQLite** · **pnpm**

```bash
pnpm install
pnpm run tauri dev          # 启动桌面端开发环境
bash scripts/verify.sh      # 运行完整前后端构建、测试、Lint 与 Clippy 检查
```

> 打包发布由 GitHub Actions 自动完成签名与更新产物生成（本地需配置 `TAURI_SIGNING_PRIVATE_KEY` 等环境变量方可执行 `pnpm run tauri build`）。

---

## License

[MITNC-1.1](LICENSE) (MIT + No Capture License)
