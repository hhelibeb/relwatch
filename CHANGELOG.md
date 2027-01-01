# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.27.0] - 2027-01-01

### Added
- 主窗口与独立详情窗启用无边框自定义标题栏，Windows 11 下联动 Mica 材质与深浅主题。(`b8835f1`)
- Windows 系统托盘新增自绘右键菜单，支持跟随应用主题与多屏自适应定位。(`b54d2c4`)
- 新增全局快捷键唤起或隐藏主窗口，可在设置页「常规 → 启动与窗口」开启并录制热键。(`b73caad`)
- 新增定时自动轮转备份，可在设置页「数据」配置备份周期、保存目录与保留份数。(`4d30591`)
- 新增启动与定期静默检查更新，有新版本时在顶栏显示角标并支持弹窗直接安装。(`4d30591`, `4d472e6`)
- AI 设置新增摘要/翻译最大并发数与独立翻译目标语言配置，并增强摘要结果的格式兼容性。(`94530d4`)
- 监控源支持按源单独设置轮询间隔，GitHub 与 Hugging Face 接入条件请求复用与增量翻页。(`a266d8d`)

### Changed
- 优化版本详情内嵌视图的布局、滚动锁定与返回交互体验。(`b55923c`)
- Agent 设置页的工作目录、Skill 路径与可执行文件支持通过系统弹窗直接选择。(`b33f0ff`)
- 补全桌面通知、系统托盘菜单及多处界面文案的中英文国际化，切换语言后实时生效。(`6c20b31`)
- 项目许可协议由 MIT 切换为 MITNC-1.1（MIT + No Capture License）。(`6b91cd7`)
- 依赖升级（`vue`、`vite`、`highlight.js`、`tauri-winrt-notification` 等前后端 patch / minor 版本）。(`a573ff7`, `73c1ca4`, `7c5a1e2`)

### Fixed
- 修复右键菜单三级子菜单向左展开时折返遮挡父菜单的问题。(`8bdbc2a`)
- 修复日历热力图悬停提示在靠近视口边缘时被挤窄或超出屏幕的问题。(`32ad3aa`)
- 修复筛选下拉菜单悬停滞留问题，补齐点击外部、按 Esc 及窗口失焦自动收起交互。(`e2c2509`)
- 修复快速切换 AI 用量统计筛选条件时，旧请求响应覆盖新结果的问题。(`91e739c`)

### Security
- 升级 `zbus`（5.19.1 / 6.9.0），修复 RUSTSEC-2026-0724 漏洞。(`e2eb850`)

### Removed
- 移除「稍后提醒」与「AI 重要度分级」功能，升级或导入旧备份时自动恢复已延后条目并暂停受影响的自动化规则。(`fec54e1`)

## [1.26.0] - 2026-12-22

### Added
- 新增通用 RSS / Atom 订阅源支持，输入网页链接可自动发现订阅地址，并支持历史抓取与自动化规则联动。(`f60c485`, `74ddc3f`)
- 监控源设置新增按源 AI 摘要开关，可单独设为「跟随全局 / 开启 / 关闭」。(`d8b4007`)
- 版本详情支持在独立窗口中打开，便于多条更新说明并排对照阅读。(`bca4a2f`)
- 新增选中文本右键直接发送到 Agent 的快捷入口，并统一应用内右键菜单体验。(`a04e261`)
- 主窗口自动记忆并恢复位置、尺寸与最大化状态，拔除外接显示器时自动居中显示。(`343cbe6`)
- Windows 版设置页支持一键将 `relwatch-cli` 添加或移出用户 PATH，安装与卸载过程同步自动维护。(`92bcabf`, `ece7e30`)

### Changed
- 版本详情、自动化规则编辑与 AI 用量统计由大弹窗改为内联二级视图，浏览与返回切换更连贯。(`bca4a2f`, `77b95b0`)
- AI 翻译与 Agent 流式输出期间自动补全未闭合的 Markdown 语法，消除逐帧闪烁与破损链接图片。(`eeff95f`)
- Windows 安装与卸载向导换用定制品牌图标、侧栏图与页眉图。(`7112d67`)
- 依赖升级（`tauri`、`reqwest`、`rusqlite`、`vue`、`vite`、`highlight.js` 等前后端依赖）。(`c5d1c00`, `9f64c89`, `1f128aa`, `bdbf940`, `31f78f6`)

### Fixed
- 修复 Agent 回复气泡与 Markdown 表格撑宽容器导致出现横向滚动条的问题。(`0cfdf8d`)

### Security
- 升级 `rustix` 至 1.1.6，修复 RUSTSEC-2026-0486。(`c5d1c00`)
- 升级 Tauri 至 2.13 并收敛依赖树，消除 `glib` RUSTSEC-2024-0429 告警。(`9f64c89`)

## [1.25.0] - 2026-12-15

### Added
- 新增外部 Agent 本地控制接口与随包伴生工具 `relwatch-cli`（支持 CLI 与 MCP Server），可在设置页切换权限、复制 MCP 配置或导出 Skill。(`83858a6`, `1d925c8`, `439c4e1`, `ae0918f`)
- 内置 Agent 面板新增本地控制面反查与安全写开关，允许 Agent 直接查询应用内数据并带防递归保护。(`3059ac4`, `125c403`)
- 设置页新增全局搜索（支持 Ctrl+F 跨面板定位高亮），并支持一键清除已存的平台凭据。(`cfc1f1f`)
- Agent 工作区工具调用与输出卡片支持折叠摘要，消息正文、参数与输出均支持一键复制。(`1bfa86a`)

### Changed
- 设置页按功能重新分组，侧栏与字段级标示未保存改动。(`cfc1f1f`)

### Fixed
- 修复应用内检查更新下载安装包时，匿名配额耗尽触发 403 失败的问题。(`0ef445c`)

## [1.24.0] - 2026-12-07

### Added
- 新增事件自动化，支持配置规则与护栏，在发现新内容或摘要完成时自动通知或调用 Agent 执行，支持规则试跑与独立会话追踪。(`fe86223`)
- 新增暖纸（Paper）主题，柔和纸色底配低饱和文字，长时间阅读更新说明更护眼。(`fe97e3f`)

### Changed
- Agent 工作区单条指令支持 `@` 同时引用多个 Skill。(`fe86223`)
- 顶栏收拢为 48px 单行通栏与圆角胶囊页签，同步优化画布层级、版本胶囊及 Agent 输入区外观。(`1944445`, `0f4e0b5`, `0aaf2a9`, `85da69e`)
- 版本列表未读条目以左侧色条突出标识，已读条目收起状态标签，扫视更清爽。(`ad1319a`)
- AI 翻译前先本地判定正文语种，已是目标语言的内容跳过检测与翻译请求，响应更快、更省 Token。(`49f3ff7`)
- 依赖升级（`vitest`、`jsdom`、`dirs`、`quick-xml` 等前端与 Rust 依赖版本）。(`413b739`, `ea2af25`)

### Fixed
- 修复版本列表行高抖动与控制台持续报 `ResizeObserver loop` 错误的问题。(`911357e`)
- 修复 Agent 异常退出后流式状态不结束、连续修改配置吞掉重启请求及历史消息归属错乱的问题。(`55a5767`)
- 修复导入含未结束 Agent 任务的备份后，对应会话被永久占用、重启前无法发新消息的问题。(`66bb0a3`)

### Security
- 升级 `serde_json` 至 1.0.157，修复 RUSTSEC-2026-0649 / RUSTSEC-2026-0650。(`ea2af25`)
- 收紧代理 TUN fake-ip 环境下的连接目标校验，堵住 DNS 重绑定绕过窗口。(`a29d959`)
- 外链打开守卫补充拦截回环、未指定与链路本地地址，防止打开本机敏感端点。(`31cfc43`)

## [1.23.0] - 2026-11-28

### Added
- 版本列表支持批量选择与一键全部标为已读，常用状态操作可一次处理多条。(`4c7bc62`)
- 监控源批量操作改为单条命令执行，中途失败不再留下半完成状态；新增按源全部标为已读。(`665f695`)
- 图片查看器支持旋转与 R 快捷键。(`e77b978`)
- 版本卡片封面改走内置查看器，低清封面自动升级为高清。(`248f53f`)
- 重绘应用图标，托盘与关于页统一使用新品牌图。(`b744d73`)

### Changed
- GitHub 源开放预发布版本开关。(`4bb3653`)
- 依赖升级（`vite`、`vue`、`marked`、`@tauri-apps/cli` 等 patch / minor 版本）。(`f2f349e`)

### Fixed
- 修复通知定位留下键盘选中框、鼠标操作光标不消失的问题。(`c49d1c4`)
- 修复后台生成的摘要要等手动刷新或下一轮轮询才显示在卡片上的问题。(`e9a9f54`)
- 修复窗口最小化后面板宽度被写成最小值、分隔条拖拽卡住、托盘点击反而隐藏窗口的问题。(`b95188c`)
- 修复 Agent 流式命令输出不显示、重启后模型配置丢失、后台消息拽走阅读位置、轮询卡死及菜单 Esc 误最小化窗口的问题。(`b553258`, `414e343`)
- 修复版本摘要截断位置错误、虚拟列表行高不更新导致卡片重叠的问题。(`da8a51e`)
- 修复聚合视图批量选择误伤未展开分组版本的问题。(`fb2b46e`)
- 修复旧运行事件污染新回答、会话历史在切换模型或压缩后丢失的问题。(`579c912`, `768c80b`)
- 修复 YouTube 直播更新被视频挤出抓取窗口、封面取不到高清档位的问题。(`8df742a`, `777b69d`)
- 修复 Agent 取消或删除会话时残留事件影响下一次任务的问题。(`321e8c5`)
- 修复 Windows 凭据读取空数据、通知线程 COM 初始化不配对的问题。(`96e4a97`)

### Security
- 通知外链与 B 站登录窗口补齐 URL 协议白名单，堵住协议降级与伪造 host。(`1b2dda2`)
- 收口 SSRF 豁免、分页同源校验、命令行注入与会话路径穿越等安全边界。(`308bfd5`)

## [1.22.0] - 2026-11-26

### Added
- 版本说明里的代码块支持语法高亮、语言标签与一键复制。(`a484fe9`)
- 详情正文的图片可就地放大查看，支持滚轮缩放、拖动与打开原图。(`0ea8c44`)
- 列表搜索命中在条目上高亮，可见字段未出现关键词时额外给出正文命中上下文。(`0ea8c44`)
- 详情弹窗支持 Ctrl+F 页内查找、命中跳转与高亮。(`7b9a5ed`, `47266f9`)
- Agent 工作区聊天支持 Ctrl+F 页内查找。(`69b60b8`)
- 详情弹窗底栏可直接标记已读、忽略、稍后提醒，或把版本发送到 Agent。(`429bc64`)
- 新增设置项「打开详情自动已读」，可选择关闭、打开时标记、翻页时也标记。(`429bc64`)

### Security
- 升级 `cookie` 至 0.18.3，修 RUSTSEC-2026-0594。(`c768631`)
- 升级 `tokio` 至 1.53.3，修 RUSTSEC-2026-0386。(`c768631`)
- 升级 `url` 至 2.5.9，修 RUSTSEC-2026-0592（嵌套 `blob:` URL 取 origin 时栈溢出）。(`3ed2824`)

### Changed
- 统一设置页与源菜单的表单控件外观：勾选类统一品牌色，下拉框改自绘箭头、宽度按最长选项自适应。(`5de4e1b`)

## [1.21.0] - 2026-11-11

### Added
- 日历视图支持按年月跳转，另有「回今天」一键回到当前月。(`c550fab`)
- 版本列表支持 j/k 键上下移动、Enter 打开当前条目。(`c550fab`)
- 视图与筛选条件重启后保留上次的选择。(`c550fab`)
- Tab 遍历页签、筛选、菜单项与日历翻页时都有可见焦点框。(`7781f74`)

### Fixed
- 修复深色主题下筛选计数、统计弹窗选中页签、日历今日标记看不清的问题。(`7781f74`)
- 修复 AI 用量圆环图配色与界面割裂、深色下刺眼的问题。(`7781f74`)
- 修复菜单分组标题、会话时间等文字对比度不足，Agent 工具输出与失败原因难以辨认的问题。(`26ee771`)
- 修复监控源分组图标显示为空白的问题。(`26ee771`)
- 修复日志、代码块、Agent 输出与设置页文本框字形不一致的问题。(`d19e3fc`)
- 修复开启代理 TUN 模式后视频封面全部显示为空的问题。(`b5e6e13`)
- 修复发送消息后输入区残留一条引用悬浮提示的问题。(`2ec073e`)

### Security
- 升级 `zip` 至 9.2.2，修 RUSTSEC-2026-0429（high：解压声明超额 symlink 尺寸的包会直接终止进程）。(`cef7087`)
- 升级 `rusqlite` 至 0.41.1，修 RUSTSEC-2026-0459（medium：CVE-2026-119375）。(`1fe0ef8`)
- 升级 `rustls-webpki` 至 0.103.16，修 RUSTSEC-2026-0382 / 0383。(`378a762`)

### Changed
- 依赖升级（`vite` 8.3.5、`marked` 18.1.2、`@tauri-apps/cli` 2.12.4 等 patch / minor 版本）。(`523f81e`, `c2d1598`)

## [1.20.0] - 2026-10-20

### Added
- 列表补齐空、加载、失败三态：加载显示骨架屏，失败给出错误原因与重试入口。(`e199d90`)

### Fixed
- 修复月历视图在 980px 窗口下要看全一个月仍需滚动的问题。(`39f0081`)
- 修复热力图格内的今日标记与条目数量对比度不足、难以辨认的问题。(`39f0081`)
- 修复拖动 Agent 面板宽度会连带改变主界面宽度、面板宽度收起后丢失的问题。(`5ef4cfa`)

### Changed
- 界面配色与尺度统一：全站收敛为一套色板，字号、圆角、层级、动效分档。(`e199d90`)
- 列表悬停反馈统一为背景抬升，日志级别改由左侧色条区分。(`e199d90`)
- 版本列表的「稍后提醒」「阅读全文」改为悬停时显示，与版本号重复的标题不再渲染。(`1f2ccb4`)
- 依赖升级（`vite`、`vue`、`dompurify`、`marked` 等 patch / minor 版本）。(`da9fa43`)

## [1.19.1] - 2026-10-17

### Security
- 升级 `rustls` 至 0.23.46，修 4 项 TLS 公告（RUSTSEC-2026-0346 / 0347 / 0348 / 0349：会话密钥经 `Debug` 外泄、ECH 拒绝后向外部服务器发送缓冲数据、Brotli 证书解压可预占至 1 GiB、未认证 ServerHello 可降级后续连接密钥交换）。(`5c41df6`)
- 升级 `source-map-js` 至 1.2.2，修 GHSA-68fv-2mgg-jv7q（indexed source-map offsets 引发 event-loop DoS）。(`48b71f8`)
- 日志文件不再明文写入凭据，YouTube `&key=`、代理 `user:pass@` 等在落盘前统一脱敏。(`0d286ed`)

### Fixed
- 修复同一检查周期内出现多条新版本时，第 2 条起被永久漏抓的问题。(`c225d8a`)
- 修复抓取中途失败被记为检查成功、失败被忽略的问题。(`c225d8a`)
- 修复未配 Token 时 GitHub 限流会连带禁用全部 GitHub 源的问题。(`c225d8a`)
- 修复 HuggingFace 抓取阻塞后台任务、拖慢其他源并发检查的问题。(`0d286ed`)
- 修复数据库升级中途失败后永久缺列、重启也不会自愈的问题。(`01855b0`)
- 修复抓取任务异常退出被静默吞掉、源显示健康但内容已停更的问题。(`0d286ed`)
- 修复正式版日志不落盘、出问题拿不到排障线索的问题。(`0d286ed`)
- 修复版本列表搜索框逐键输入卡顿的问题。(`a9caa64`)
- 修复隐藏的标签页跟随主界面一起重算、拖慢输入与切换的问题。(`0ffb57b`)
- 修复 AI 用量统计里源名称显示为机器 ID 的问题。(`fb700da`)
- 修复 AI 用量热力图提示框被裁掉、贴边溢出、窄窗口下被压扁，看不到用量的问题。(`d087d93`)

### Changed
- AI 用量弹窗顶部高亮显示今日用量，复制入口并入选项卡行。(`d087d93`)
- 依赖升级（`vite`、`typescript-eslint`、`@types/node`、`globals` 等 patch / minor 版本）。(`f076c0a`)

## [1.19.0] - 2026-10-01

### Added
- 翻译支持流式渲染。(`351819e`)
- 视频封面右键菜单新增封面专属操作：复制封面图片、复制封面图片链接、打开封面图片。(`1566d74`)
- 设置页新增「并发会话数」（1–8），多个 Agent 会话可并行执行，超出上限的会话排队等待。(`6619908`)

### Fixed
- 修复同一时刻关闭再打开右键菜单时，菜单停在上一次落点的问题。(`16e29f9`)
- 修复窗口隐藏或失焦后重新聚焦时，已经消失的临时提示重新冒出来的问题。(`9138131`)

### Changed
- 优化翻译的首字延迟。(`351819e`)
- 依赖升级（`dompurify`、`eslint-plugin-vue` patch 版本）。(`cc36e7e`)

## [1.18.0] - 2026-09-27

### Added
- Agent 工作区显示会话上下文水位（百分比 / 模型窗口，自动压缩时标注），与 pi footer 口径一致。(`0dfe6b6`)
- 版本列表不再截断在 200 条，更早的历史版本在列表、日历、聚合视图与来源计数中均可访问。(`583281a`)
- 源设置支持按源开关：拉取历史与检查预发布可逐源选择跟随全局、开启或关闭。(`e9ef330`)

### Fixed
- 修复通知发送失败后静默丢失的问题，现会留下日志并在下一轮重发。(`e9ef330`)
- 修复断路器把配额、限流、凭据类失败误判为源故障而停止检查的问题。(`e9ef330`)
- 修复发布时间戳格式不一致导致真正最新的版本被标为已读、漏掉通知的问题。(`583281a`)
- 修复卡片头部被版本号挤占导致仓库名显示不全的问题；卡片不再渲染「预发布」文字。(`71a6bf5`)

### Changed
- 版本列表载荷不再随库存增长：非视频类源只带正文预览，详情弹窗按需取全文。(`583281a`)
- 全文搜索索引改为增量维护；未能覆盖的早期正文会明确标注「仅搜索近期正文」。(`583281a`)
- 撤掉未生效的按源检查间隔设置，检查周期统一跟随全局，避免按源配置静默降频。(`e9ef330`)
- 依赖升级（`tauri-plugin-updater`、`eslint`、`marked` 等 patch / minor 版本）。(`46db60f`)

## [1.17.3] - 2026-09-20

### Security
- 升级 `rustls` 修复 TLS 1.3 握手相关漏洞（RUSTSEC-2026-0285 / GHSA-2mjx-qc3c-rqvc，CVSS 5.3），级联 `rustls-webpki` → 0.103.15。(`dd10f42`)

### Fixed
- 修复点托盘「退出」后应用卡死无响应、只能强制结束进程的问题。(`1243a5d`)
- 修复点托盘或通知时窗口不到最前、看起来像没打开的问题；窗口最小化时点托盘无反应一并修复。(`014c337`)
- 修复系统休眠唤醒后轮询长时间空等、迟迟不恢复检查的问题。(`36b87c3`)
- 修复 Agent 工作区重试时覆盖用户刚选的模型、换模型重试仍撞同一错误的问题。(`1719342`)
- 修复 Agent 工作区新采集到的版本拖入后显示为 `release #数字`、认不出是哪个版本的问题。(`b236c7f`)
- 修复 Agent 提交成功后输入区仍残留引用与 skill、会随下一轮误带出去的问题。(`5afc637`)

### Changed
- 依赖升级（`vue`、`vite`、`eslint`、`marked`、`dompurify` 等 patch / minor 版本）。(`7ae305c`)

## [1.17.2] - 2026-09-12

### Security
- 主窗口导航守卫下沉到 Rust 层：主窗口改由 Rust 建窗（`tauri.conf.json` 静态窗口配置迁入 `WebviewWindowBuilder`），`on_navigation` 只放行自家 origin（`tauri://localhost`、`http://tauri.localhost` 与 devUrl），http(s) 外链交系统浏览器打开，`*.localhost` 自定义协议域与 `file:` 等一律拦截并记日志。前端五重防线（外链守卫 / DOMPurify / CSP / 新窗拒绝 / 禁拖放）被绕过时，任意内容成为主窗口文档这条路径从根源上不再可达。
- 响应体限流全域收口：新增 `http::read_json_limited`（复用既有流式累加 + 超限中断），补齐 GitHub / HuggingFace / B 站 / DeepSeek 仍在用 `resp.json()` / `resp.text()` 的漏网调用点，上限 16MB。恶意超大响应由「内存耗尽」降级为一次解析失败。
- media 网关增加 Content-Type 白名单与 `X-Content-Type-Options: nosniff`，CSP 同步收紧；B 站登录窗补顶层导航白名单（此前唯一有条件可达的注入路径）。
- 凭据不再明文落库：`check.failed` 曾把 reqwest 原始错误文本整段落库（含 `…&key=AIzaSy…`），而日志留 14 天、可搜索可导出，等同凭据外泄。新增 `redact` 模块作为唯一出口过滤器，覆盖 URL userinfo、敏感 query 参数（key / token / …）与已知凭据形状（AIza / ghp_ / sk-…），接入日志写入、`sources.last_check_message` 唯一写入者与 `poll` 失败分支（该文本还会进 Toast），并以 Migration 18 一次性清洗历史明文行（分批游标，失败下次重试）。配套新增 CI 护栅测试，禁止绕过该模块直写 logs 表。
- 依赖漏洞修复：`h2` → 0.4.19（RUSTSEC-2026-0258）、`quick-xml` → 0.41（RUSTSEC-2026-0194 / 0195）、`tauri-winrt-notification` → 0.7.3；新增依赖审计 CI（`audit.yml`，push / PR + 每周一定时）与 `audit.toml` 白名单（只放行当前不可达条目并附解除条件）。

### Fixed
- B 站登录窗口闪退 / 卡死（自 v1.16.0 引入的回归，实测 AppHangB1）。三处缺陷叠加、逐层暴露：同步命令在主线程建窗自我死锁（WebView2 回调依赖被占死的主线程消息泵）；登录窗与主窗口共用 WebView2 用户数据目录导致创建失败（注入 `--proxy-server` 时触发，而该失败在上游仅 log 不返回、`build()` 仍为 `Ok`）；失败被吞导致按钮永久 busy。分别改为 async + 子线程建窗、独立数据目录、建窗后探活。
- 备份导出支持覆盖已存在文件：此前在保存对话框选中旧备份并确认「覆盖」时，SQLite 报 `file is not a database`，用户看到的错误与真实原因无关。改为先导出到同目录临时文件、成功后再改名覆盖（失败时旧备份原样保留），路径由字符串拼接改为绑定参数。
- 未处理异常不再静默：release 版无控制台，`app.config.errorHandler` / `unhandledrejection` / `window error` 中的异常此前既无提示也无落库，用户报障只有「点了没反应」。现捕获 → 按 key 节流 60s → 截断堆栈（≤2KB）→ Toast → 落库（新命令 `report_frontend_error`）。
- 日志写入失败降级：日志写入本身失败（DB 锁 / 磁盘异常）时不再连兜底通道一起静默，改为写 `logs/fallback.log`（1MB 轮转为 `.1`），不重试 DB 以免放大锁竞争。
- 请求错误细分根因：reqwest 对 send 失败的 `Display` 不含根因，现网 `check.failed` 无法区分 DNS / TLS / 代理 / 重置 / 超时；新增 `describe_request_error` 按 `is_timeout` / `is_connect` 分键并追加 `source()` 首层文本。

### Changed
- 依赖 patch 升级（`h2`、`quick-xml`、`tauri-winrt-notification` 等，`Cargo.lock` 同步）。
- 清理死代码与失实配置：移除空集的 `clipboard-manager:default` 权限（避免后人误认为前端写路径已放行）；去掉 `release.flag_changed` 模板多余的 `group=` 前缀。
- 补充回归测试：前端全局错误兜底、备份导出覆盖 / 路径含单引号 / 失败不留临时文件、B 站建窗与探活约定、凭据脱敏护栅；release skill 文档补 Release Note 详略原则与三方一致性校验。

## [1.17.1] - 2026-09-11

### Fixed
- SSRF 防护升级：目标域名解析后把已通过公网校验的 IP 组固定给 HTTP 客户端，堵住「校验时解析 A、请求时重解析成 B」的 DNS 重绑定绕过；DNS 解析失败/无结果由放行改为拒绝（fail-closed）。下载与图片网关每跳均应用。
- 通知点击定位到对应版本：不再回填搜索词做模糊过滤，改为下发目标 id + 递增令牌精确下钻，重置筛选并滚动高亮目标行；目标已被删除时提示「未能定位到该版本」。
- 剪贴板写入收敛到 Rust 路径（主线程 arboard），右键菜单等场景的复制不再静默失败；新增失败 Toast 提示。
- Escape 逐层退出：输入框聚焦时第一次 Esc 退出输入框、第二次才最小化到托盘；修复此前任意输入框获得焦点即导致全局 Esc 完全失效（影响主界面搜索框、设置页、Agent 工作区等全应用）；输入法组合期不介入，会话重命名输入框独占 Esc。
- Agent 工作区落区按拖拽类型分流：拖动选中文本不再被误判为实体拖拽，输入框原生的「拖入即插入」恢复正常。
- 数据库并发与深度搜索卡顿：连接补 `busy_timeout=5000`，避免 WAL 并发写偶发 `database is locked`；`version_bump` 由每条插入重算（历史模式首拉退化为 O(N²)）改为批量保存收尾统一重算一次；深度搜索索引重建改为 rAF 单飞帧合并，不再阻塞主线程。

### Changed
- 依赖 patch 升级（`@types/node`、`globals`、`typescript-eslint`、`tauri-plugin-notification`、`tauri-plugin-updater` 等）。
- 清理死代码并恢复测试对生产路径的约束力；修正注释与实现脱节之处；补剪贴板复制失败与 Esc 逐层退出的回归测试。

## [1.17.0] - 2026-09-06

### Added
- 版本列表筛选与旗标标记：版本条目支持旗标收藏（六色旗标，右键唤出换色菜单，支持键盘唤出），Rust 侧旗标状态随库持久化；筛选栏支持按旗标与版本类型过滤，漏斗面板收敛来源分组与状态入口。
- 「显示重要度」设置项（默认关闭）：关闭时隐藏卡片与详情的重要度徽标、配色及漏斗相关分组筛选；AI 摘要生成与「按重要度通知」不受影响。

### Fixed
- Agent 工作区引用可读名按源类型分发：GitHub 版本/源显示 owner/repo 而非仓库描述，视频源仍显示频道名/UP 主名。

### Changed
- README 文档更新：截图内联至版本浏览与 Agent 工作区小节，新增 Agent 使用示例图；版本浏览小节补充全文搜索与标记分组说明。

## [1.16.0] - 2026-09-05

### Added
- AI Token 用量统计：记录摘要、翻译、语言检测、连接测试的真实 token 消耗，设置页弹窗提供逐日热力图与按监控源、按操作类型的用量视图。
- 显示设置字体大小调节：WebView 页面缩放（80%–150%）+ 窗口尺寸跟随，保持可见内容量不变。
- Release 远程图片经 media 图片网关按应用代理设置下载（逐跳 SSRF 校验、SHA-256 缓存、大小与时效上限）；B 站登录窗改由 Rust 按代理策略建窗。
- 更新链路操作日志：检查 / 下载 / 安装全程落库，错误文本中的代理凭据自动脱敏。

### Changed
- 后台翻译批异步化：轮询与手动检查不再被翻译耗时拖累，失败摘要自动后台补全；DeepSeek 超时分级、重试判定扩展（429 / 520 / 524 / 网络层错误）。
- 网络出口代理策略收敛为单一判定来源，非法代理 URL 报错本地化；CSP 收紧（img-src 仅放行 media 源）。

### Fixed
- DeepSeek 翻译长文在句子中间被截断的问题（翻译截断与 max_tokens 对齐）。
- AI 客户端构建失败静默无日志的问题。

## [1.15.0] - 2026-09-02

### Added
- 发布列表全文搜索：支持对元数据与 AI 摘要的常规搜索，以及针对 Release 正文与译文的深度搜索。
- 点击通知主体即可唤起主窗口并定位到对应版本（Windows / Linux）。

### Changed
- README 功能说明术语更新。

### Fixed
- Agent 工作区会话「⋯」菜单在窄侧栏下被裁剪、显示不全的问题。
- 拖拽引用时提示不再遮挡发送按钮。

## [1.14.0] - 2026-09-01

### Added
- 应用内检查更新：发现新版本后可直接下载并安装，更新检查的代理设置与全局网络代理保持一致；新版本 Release 说明可在应用内弹窗直接查看，不再跳转浏览器。

### Changed
- 关于页仓库地址改为可点击超链接，并更新应用描述。

### Performance
- Agent 工作区流式渲染与列表刷新性能优化。

## [1.13.0] - 2026-08-29

### Added
- Agent 会话恢复：索引丢失的会话自动补回侧栏并标记「已恢复」。
- Agent 消息失败/超时/取消后可「重试 / 编辑后重试」，失败时已生成内容保留。
- Agent 工作区支持本地文件附件（最多 10 个、总量 20 MB）。
- 全局队列可视化：侧栏显示运行状态点，被占用时横幅提示并可一键跳转停止。
- 会话上下文水位提示，接近上限时建议开新会话。
- 运行历史面板：查看耗时、模型、状态与引用实体，超时可就地调整时长。
- pi 常驻进程健康指示与一键重启。
- 会话词元与成本统计。
- 会话重命名、标题搜索，会话可导出为 Markdown / JSON。
- 单次提交可临时覆盖模型，提交前预检模型可用性。

### Changed
- Agent 工作区可靠性加固：消息与运行记录精确关联、同会话并发提交守卫、停止操作优先作用于运行中的任务、Windows 下停止可彻底回收进程树、应用重启遗留的运行不再误判重跑。
- 中文界面将 token 统一译作「词元」。
- 标题栏 Agent 开合按钮与「立即检查」之间增加分隔线，避免误触。
- 调整 README 格式并提升表述清晰度。

### Fixed
- 静音源的新版本不再点亮托盘红点，静音/取消静音时角标实时刷新。

## [1.12.0] - 2026-08-22

### Added
- 新增 Agent 工作区（可选功能，默认关闭，不开启时应用行为与旧版一致）— 右侧聊天面板直接与本地 pi Agent 多轮对话；可将监控源、版本记录拖入对话作为上下文，输入 @ 快速调用 Skill；不止于分析解读，还可执行实际处理任务；支持会话级模型选择、会话管理与本地会话记录；pi 路径、工作目录、Prompt 追加、超时时长均可在设置中调整（当前仅支持 pi）。
- AI 设置支持任意 OpenAI 兼容 API — API 地址兼容根地址 / 带 /v1 / 完整端点三类填法自动归一化，强制非流式以适配中转服务，设置页实时预览最终请求端点，移除官方域名二次确认。

### Changed
- README 更新：新增 Agent 工作区介绍，AI 能力改为 OpenAI 兼容 API 表述，移除暂不支持平台的描述。

### Fixed
- AI 翻译失败时回传真实结果，版本详情不再永久停留在「翻译中」。
- Hugging Face 模型保存纳入单源超时控制，防止轮询锁被长期占用。
- 特定场景下同一版本重复通知的问题：Release 入库改为事务化写入并加固通知标记。

### Security
- SSRF 防护增强：下载重定向改为手动逐跳校验，DNS 解析失败按 fail-closed 处理，不再放行可能导向私网地址的请求。

## [1.11.1] - 2026-08-13

### Added
- 版本列表与监控源搜索框显示当前符合条件的数量徽标。

### Fixed
- YouTube / B 站通知标题显示频道名 / UP 主名并带来源标签，正文只保留视频标题。

### Changed
- README 功能清单按当前能力重写并更新界面截图。

## [1.11.0] - 2026-08-10

### Added
- 版本列表支持按来源类型筛选（GitHub / Hugging Face / YouTube / B 站），视图切换折叠为下拉。
- 监控源列表支持按来源类型排序。
- 功能使用统计：按钮点击埋点采集、本机 SQLite 存储，设置页可开关，开发者统计面板查看。

### Changed
- 凭据设置拆分独立账号 tab，常规页精简至行为类设置。
- DeepSeek 支持配置非官方 API 地址，保存/测试连接前弹窗二次确认。
- DeepSeek 模型名与 API 地址占位符国际化。
- 版本卡片「阅读全文」按钮统一右对齐（含视频卡片无播放量时），不再因来源类型左右漂移。
- 摘要卡片摘要显示 3 行截断（前两行满行，第三行在按钮处截断），「阅读全文」按钮悬浮嵌入第三行右侧；不足两行时按钮独立成行不遮挡正文。

## [1.10.0] - 2026-08-08

### Added
- 新增 B 站 UP 主监控 — 基于 web-dynamic 接口拉取动态更新（WBI 签名），支持 Cookie 一键登录。
- 视频卡片显示播放量（B 站 stat.play / YouTube Data API viewCount），无数据时自动隐藏。
- 轮询去重命中时自动刷新存量视频的播放量、封面与时长。

### Changed
- 视频卡片标题半粗强调，播放量与「阅读全文」同行显示，不额外占行。

### Fixed
- 修复不同类型监控源相同 owner/repo 时互相串源的问题。

## [1.9.0] - 2026-08-06

### Added
- YouTube 频道监控支持 RSS 与 Data API v3 双模式，可按内容类型订阅。
- 新增版本详情弹窗 — 支持图片复制、外链守卫、拖拽调整大小与上/下一版本导航；内容变化时顶边锚定，底部越出视口自动钳回。
- Toast 消息排队展示，鼠标悬浮可暂停计时。
- 日历视图以周一为起始并补热力图例，重要度以 CSS 语义色替代 emoji。
- DeepSeek 测试连接支持表单覆盖参数，先试后存。

### Changed
- 卡片内容预览简化，阅读全文集中到详情弹窗。

### Fixed
- 版本详情弹窗内按 Esc 不再误触最小化到托盘。
- snoozed 未到期状态下"忽略"按钮不再消失，稍后提醒流程保持可取消。

### Security
- 分页拉取校验 next URL 与首请求同 host，恶意 Link header 不再把携带 token 的请求导向无关域名。
- 下载前校验目标为公网地址，拒绝私网/回环/链路本地/保留地址，防止 SSRF 与内网探测。

### Performance
- 版本列表虚拟滚动，Markdown 渲染模块级缓存。

## [1.8.0] - 2026-07-27

### Changed
- 统一组件样式与配色方案，Tab 改为下划线式文字页签，主操作按钮改为墨色实心按钮。

### Fixed
- 重排 release header 视觉层级，将重要性指示常驻显示在版本号旁；对齐 source tab 各输入框间距。

## [1.7.0] - 2026-07-17

### Added
- 新增 HuggingFace 组织模型监控支持 — 对接 HuggingFace Hub API，支持按组织拉取模型列表、并行拉取 README 回填 body 与 extra_metadata 元数据（pipeline_tag/downloads/likes），ReleaseItem 展示 HF 模型元数据徽标，SourceTab 适配双源类型。
- 监控源列表显示源类型图标（GitHub / HuggingFace 品牌徽章），外观设置新增「在监控源列表显示源类型图标」开关（默认开启）。
- 数据库新增 migration 10 — releases.extra_metadata 列。

### Changed
- 后端架构治理 S1/S2/S3：新增 SourceAdapter trait 收敛源分发并消除字符串匹配，分页循环下沉至 http.rs::paginated_fetch；同步 DB 调用与注册表写入移入 spawn_blocking 避免冻结 Tauri 主线程；编排层提纯为 &Pool + &dyn Emitter 注入式可测签名。

### Fixed
- 阻断 GitHub Token 随 HuggingFace 请求泄露：共享 HTTP client 不再注入 default Authorization，token 改由 fetch_page/verify 等按请求 .bearer_auth 设置，仅 DeepSeek 单域名场景才设默认鉴权。
- 修复备份导入数据丢失窗口与旧 schema 退化：移除 import 前预 DELETE 全表死代码，导入后补跑 apply_schema + migrate 防止旧版备份缺列/缺表，并校验 master key 一致性、清空不可解密凭据并提示重新配置。
- 阻断 Tauri 主线程冻结：get_releases / search_logs / clear_logs / update_settings 改为 async，将同步 SQLite I/O 与自启动注册表写入移入 spawn_blocking；修复 apply_settings 仅看首变更项导致轮询周期变更被吞的问题，改为扫描所有变更项。
- 备份取消改用稳定 err key（err.backup_cancelled_export/import），前端经 i18n 翻译比较结果，不再依赖中文字串匹配。

## [1.6.0] - 2026-06-21

### Added
- AI 全文翻译 Release Notes — 新增「译文」视图，可在摘要 / 译文 / 原文三种视图间切换；通过设置项开关启用，轮询发现新版本时自动翻译。
- Release 全文以 Markdown 格式渲染（GitHub 风格），支持代码块、表格、链接等。

### Fixed
- 日志页并发加载不再被陈旧响应覆盖。
- 设置保存改为先写主设置再存凭据，避免主设置失败时凭据已持久化导致状态不一致。
- 打开 Release 链接改为先标记已读再跳转，避免标记失败时列表仍显示未读。
- 加载源 / Release / 设置失败或单源检查失败时显示错误提示。
- 语言切换后右键菜单标签与对话框标题实时更新。
- 右键菜单自动钳位到视口内，避免边缘溢出。
- 批量静音跳过已暂停的监控源，与单源静音语义一致。
- 保存设置失败时回滚 UI 语言到已持久化语言。
- 月份导航增加下限保护；点击打开的下拉不再因鼠标移出而自动关闭。

## [1.5.1] - 2026-06-16

### Added
- macOS 通知支持（osascript），发现新版本时弹出系统通知。
- macOS 开机自启动支持（launchd），启动时自动最小化到系统托盘。

### Fixed
- 修复 TypeScript 构建时的 setProps 类型断言错误。

### Changed
- 从 npm 迁移至 pnpm，提升依赖安装性能与磁盘效率。
- 配置 vitest 前端测试覆盖率工具，优化 ReleaseSearchBar。
- pre-commit 增加 TypeScript 类型检查，提前捕获构建级错误。
- README 功能表标注 macOS 支持状态。

## [1.5.0] - 2026-06-11

### Added
- 开机自启动设置 — Windows（注册表）和 Linux（.desktop 文件）支持，
  启动时自动最小化到系统托盘。
- 监控源搜索增加结果计数、空结果提示和模式切换按钮状态指示。

### Changed
- 安全策略加固 — 收紧 CSP 限制，移除不必要的 shell 权限。
- 将 `db.get().unwrap()` 等潜在 panic 调用替换为优雅错误处理，
  提升运行时健壮性。

## [1.4.1] - 2026-06-08

### Added
- Escape 键逐层退出到系统托盘 — 右键菜单、搜索框、设置页统一退出链，长按或顶层退出系统托盘。

### Fixed
- 托盘红点改为基于未读计数(而非待通知计数)，已通知未点击的 release 不再导致红点消失。
- 前端未读状态函数增加 `snooze_until` 参数，未到提醒时间的已 snooze 条目不再计入未读。

### Changed
- 忽略 Windows 保留设备名 `nul`，优化筛选栏响应式布局。
- AGENTS.md 补充 Commit 工作流说明。

## [1.4.0] - 2026-06-06

### Added
- 监控源列表支持搜索、排序与批量操作。输入框可在添加与搜索双模式间切换；支持按名称、状态、添加时间排序及升降序切换，排序偏好持久化到 localStorage；新增选择模式，支持全选、批量暂停/恢复/静默/取消静默/删除。

### Changed
- 提取 ContextMenu 为公共组件，优化选择菜单体验。

## [1.3.4] - 2026-06-05

### Added
- 应用图标更新为高分辨率雷达主题，新增托盘角标图标。

### Changed
- 轮询模块 DB 锁获取从 panic 改为优雅错误处理，提升稳定性。

### Fixed
- 空值和无效日期字符串不再导致渲染异常。

## [1.3.3] - 2026-06-03

### Added
- Release 右键菜单支持删除功能。

### Changed
- 加密系统升级：OS keyring 托管 master key，支持 v1→v2 密文自动迁移，避免无限重试。
- Release 获取支持完整分页拉取：fetch_history_count=0 获取全部历史版本，上限从 50 提升到 100。
- i18n 渲染引擎重构为 OnceLock 惰性静态初始化，提取辅助函数。
- i18n 系统基础打磨：添加 JSDoc、类型保护、语言回退修复。
- 日志渲染现在使用所选语言而非硬编码的 zh-CN。

### Fixed
- Windows 凭据管理器持久化修复：使用 CRED_PERSIST_LOCAL_MACHINE 解决非域环境重启后凭据丢失问题。
- 右键菜单打开新菜单时关闭之前已打开的菜单，防止多个菜单重叠。
- 修复数据库并发操作及通知回调中的 panic 问题。

## [1.3.1] - 2026-06-01

### Fixed
- 重新启用被自动禁用的监控源后不再因累积的失败计数而被立即再次禁用。
- 5xx 服务器错误、网络错误、401 认证错误和 429 限流错误统一归为 WARN 级别，避免 ERROR 告警泛滥。
- 断路器自动禁用监控源的日志文案与手动暂停区分，避免用户混淆。
- 监控源因连续失败被自动禁用时发送桌面通知。
- GitHub API 错误提示统一使用国际化键格式，支持多语言翻译。
- 切换语言后输入框右键菜单标签即时更新。

## [1.3.0] - 2026-05-31

### Added
- Log entry search with i18n-rendered message field for keyword matching.
- Log level filtering (INFO / WARN / ERROR) with enhanced error level classification for different failure scenarios.
- Confirmation dialog before clearing all logs.
- Right-click context menus for input fields (cut/copy/paste/select all) and AI summary text (copy).
- Automatic source disabling after 3 consecutive fetch failures (circuit breaker); HTTP status codes are propagated into error logs for better diagnostics.

### Fixed
- Discard button now correctly restores the language and theme live preview.
- Discard changes only resets preview when language or theme has unsaved changes.
- Release search bar TypeScript type error.
- Browser keyboard shortcuts (Ctrl+S, F5, F12, etc.) no longer interfere with the application.

## [1.2.6] - 2026-05-28

### Added
- 监控源静音功能 — 静音后抑制该源的新版本通知。

## [1.2.5] - 2026-05-27

### Added
- 日志搜索支持分页。
- 自定义 AI 提示词、通知重要度阈值与条件式 AI 设置 UI。
- DeepSeek API 代理绕过开关。

## [1.2.4] - 2026-04-27

### Fixed
- Restored DEB packaging target for Linux builds.

## [1.2.3] - 2026-04-24

### Added
- Unsaved changes indicator: dirty-mark banner, field-level blue dots, and sidebar group blue dots.

### Changed
- Reorganized settings page — language and tray options moved to display settings; language selector now shows hover preview.

## [1.2.2] - 2026-04-20

### Added
- Proxy mode selection in settings (none / system proxy / custom proxy).
- Version filter button on monitor sources; unread links sync with filter state.
- Consolidated retry count and intermediate version smart notifications.

### Fixed
- Theme preview toggle inversion, tray red dot not updating after single-source check, AI summary retries, and ReleaseItem navigation order.

## [1.2.1] - 2026-04-16

### Fixed
- Synchronized `tauri.conf.json` version number to match `package.json` and `Cargo.toml`.

## [1.2.0] - 2026-04-13

### Added
- Tauri build script for CI Release workflow integration.

## [1.1.4] - 2026-04-10

### Added
- Various improvements and fixes.

## [1.1.3] - 2026-04-08

### Added
- Backup import confirmation dialog.
- Immediate poll on startup when `next_poll_at` has expired.
- Exported backup filename now includes timestamp and hostname.
- Success operations logged to the activity log.
- Token hint moved to UI description area.

### Changed
- Improved toast notification copy.

## [1.1.2] - 2026-04-06

### Added
- Light/Dark theme toggle.

## [1.1.1] - 2026-04-04

### Fixed
- Owner/repo format matching in search input.

## [1.1.0] - 2026-04-01

### Added
- Source health status indicators.
- Version status management (read/unread/ignored).
- System tray enhancements.

## [1.0.6] - 2026-03-28

### Added
- Calendar view now prevents navigation to future months.
- GitHub icon on settings page.

### Changed
- Adjusted window and calendar proportions.

## [1.0.5] - 2026-03-25

### Added
- Three release list view modes: Simple, Aggregated, and Calendar.

## [1.0.4] - 2026-03-22

### Added
- Concurrent GitHub Release queries with retry mechanism.
- Toast notification for new version availability.

## [1.0.3] - 2026-03-19

### Changed
- Tab styling optimization and spacing unification.

[Unreleased]: https://github.com/hhelibeb/relwatch/compare/v1.27.0...HEAD
[1.27.0]: https://github.com/hhelibeb/relwatch/compare/v1.26.0...v1.27.0
[1.26.0]: https://github.com/hhelibeb/relwatch/compare/v1.25.0...v1.26.0
[1.25.0]: https://github.com/hhelibeb/relwatch/compare/v1.24.0...v1.25.0
[1.24.0]: https://github.com/hhelibeb/relwatch/compare/v1.23.0...v1.24.0
[1.23.0]: https://github.com/hhelibeb/relwatch/compare/v1.22.0...v1.23.0
[1.22.0]: https://github.com/hhelibeb/relwatch/compare/v1.21.0...v1.22.0
[1.21.0]: https://github.com/hhelibeb/relwatch/compare/v1.20.0...v1.21.0
[1.20.0]: https://github.com/hhelibeb/relwatch/compare/v1.19.1...v1.20.0
[1.19.1]: https://github.com/hhelibeb/relwatch/compare/v1.19.0...v1.19.1
[1.19.0]: https://github.com/hhelibeb/relwatch/compare/v1.18.0...v1.19.0
[1.18.0]: https://github.com/hhelibeb/relwatch/compare/v1.17.3...v1.18.0
[1.17.3]: https://github.com/hhelibeb/relwatch/compare/v1.17.2...v1.17.3
[1.17.2]: https://github.com/hhelibeb/relwatch/compare/v1.17.1...v1.17.2
[1.17.1]: https://github.com/hhelibeb/relwatch/compare/v1.17.0...v1.17.1
[1.17.0]: https://github.com/hhelibeb/relwatch/compare/v1.16.0...v1.17.0
[1.16.0]: https://github.com/hhelibeb/relwatch/compare/v1.15.0...v1.16.0
[1.15.0]: https://github.com/hhelibeb/relwatch/compare/v1.14.0...v1.15.0
[1.14.0]: https://github.com/hhelibeb/relwatch/compare/v1.13.0...v1.14.0
[1.13.0]: https://github.com/hhelibeb/relwatch/compare/v1.12.0...v1.13.0
[1.12.0]: https://github.com/hhelibeb/relwatch/compare/v1.11.1...v1.12.0
[1.11.1]: https://github.com/hhelibeb/relwatch/compare/v1.11.0...v1.11.1
[1.11.0]: https://github.com/hhelibeb/relwatch/compare/v1.10.0...v1.11.0
[1.10.0]: https://github.com/hhelibeb/relwatch/compare/v1.9.0...v1.10.0
[1.9.0]: https://github.com/hhelibeb/relwatch/compare/v1.8.0...v1.9.0
[1.8.0]: https://github.com/hhelibeb/relwatch/compare/v1.7.0...v1.8.0
[1.7.0]: https://github.com/hhelibeb/relwatch/compare/v1.6.0...v1.7.0
[1.6.0]: https://github.com/hhelibeb/relwatch/compare/v1.5.1...v1.6.0
[1.5.1]: https://github.com/hhelibeb/relwatch/compare/v1.5.0...v1.5.1
[1.5.0]: https://github.com/hhelibeb/relwatch/compare/v1.4.1...v1.5.0
[1.4.1]: https://github.com/hhelibeb/relwatch/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/hhelibeb/relwatch/compare/v1.3.4...v1.4.0
[1.3.4]: https://github.com/hhelibeb/relwatch/compare/v1.3.3...v1.3.4
[1.3.3]: https://github.com/hhelibeb/relwatch/compare/v1.3.1...v1.3.3
[1.3.1]: https://github.com/hhelibeb/relwatch/compare/v1.3.0...v1.3.1
[1.3.0]: https://github.com/hhelibeb/relwatch/compare/v1.2.6...v1.3.0
[1.2.6]: https://github.com/hhelibeb/relwatch/compare/v1.2.5...v1.2.6
[1.2.5]: https://github.com/hhelibeb/relwatch/compare/v1.2.4...v1.2.5
[1.2.4]: https://github.com/hhelibeb/relwatch/compare/v1.2.3...v1.2.4
[1.2.3]: https://github.com/hhelibeb/relwatch/compare/v1.2.2...v1.2.3
[1.2.2]: https://github.com/hhelibeb/relwatch/compare/v1.2.1...v1.2.2
[1.2.1]: https://github.com/hhelibeb/relwatch/compare/v1.2.0...v1.2.1
[1.2.0]: https://github.com/hhelibeb/relwatch/compare/v1.1.4...v1.2.0
[1.1.4]: https://github.com/hhelibeb/relwatch/compare/v1.1.3...v1.1.4
[1.1.3]: https://github.com/hhelibeb/relwatch/compare/v1.1.2...v1.1.3
[1.1.2]: https://github.com/hhelibeb/relwatch/compare/v1.1.1...v1.1.2
[1.1.1]: https://github.com/hhelibeb/relwatch/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/hhelibeb/relwatch/compare/v1.0.6...v1.1.0
[1.0.6]: https://github.com/hhelibeb/relwatch/compare/v1.0.5...v1.0.6
[1.0.5]: https://github.com/hhelibeb/relwatch/compare/v1.0.4...v1.0.5
[1.0.4]: https://github.com/hhelibeb/relwatch/compare/v1.0.3...v1.0.4
[1.0.3]: https://github.com/hhelibeb/relwatch/compare/v1.0.2...v1.0.3
