// ── AgentWorkspace 聊天区纯函数（模块级，无组件状态）──
// 消息块拆分 / 工具卡片文案 / run 记录解析。
// 依赖 i18n 文案的函数（runErrorText / runModelLabel / runDurationText）以 `t`
// 为参注入（调用点传入），不直接 import i18n 实例——保持模块纯函数性质与单测便利。
import type { AgentChatBlock, AgentChatMessage, AgentModelRef, AgentRunSummary } from '../../bindings'
import type { AgentEntityRefSeed } from '../../types/agent'
import { InvokeI18nError } from '../../api/client'
import { extractErrorMessage } from '../../services/feedback'

/** i18n 翻译函数形状（与 src/i18n 的 t 一致，注入以解耦全局 locale 状态）。 */
export type TranslateFn = (key: string, ...args: string[]) => string

/**
 * 实体拖拽的自定义 MIME（ReleaseItem / SourceTab 写入，AgentWorkspace 落区读取）。
 * 集中定义防两端字面量漂移——写侧改了读侧不改，拖拽会静默失效。
 */
export const ENTITY_DRAG_MIME = 'application/x-relwatch-entity'

/**
 * 本次拖拽是否为本应用的实体拖拽。
 *
 * 必须用 dataTransfer.types 探测而非 getData：dragover 阶段多数浏览器禁止读取
 * getData（安全限制），只有 types 可用。
 *
 * 用途是让落区**只拦截实体拖拽**。拖动选中文本走 text/plain，若不判类型一律
 * preventDefault，会把输入框自身的原生「拖入即插入」一并取消（回归）。
 */
export function isEntityDrag(e: DragEvent): boolean {
  return e.dataTransfer?.types.includes(ENTITY_DRAG_MIME) ?? false
}

/** 解析实体拖拽载荷；非本应用实体（含拖动选中文本）返回 null。 */
export function parseEntityDrag(e: DragEvent): AgentEntityRefSeed | null {
  const raw = e.dataTransfer?.getData(ENTITY_DRAG_MIME)
  if (!raw) return null
  try {
    const entity = JSON.parse(raw) as AgentEntityRefSeed
    return entity.kind === 'source' || entity.kind === 'release' ? entity : null
  } catch {
    return null
  }
}

/** run 状态文案（agent.status_* i18n 键；RunBanner 状态条与消息区失败气泡共用）。 */
export function runStatusLabel(status: string, t: TranslateFn): string {
  return t(`agent.status_${status}`)
}

/** 正则转义：skill 短名可能含 . - 等元字符（如 code-review）。 */
export function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

/** pi 展开 /skill: 命令时把 skill 全文注入 user 消息（<skill name=…>…</skill>）。
 * 折叠为空白：skill 徽章由 run.skill_path 渲染，避免全文刷屏（对齐 pi TUI 的「加载 Skill」提示）。 */
export function stripSkillBlock(text: string): string {
  return text.replace(/<skill name="[^"]*"[^>]*>[\s\S]*?<\/skill>\s*/, '')
}

/** 用户气泡显示文本拆分（纯函数）：
 * - main：<用户指令> 标签内的用户真实指令（skill 块已剥离）
 * - folded：标签外的模板脚手架（订阅说明 / 外部数据区 / 不可信声明等）
 * 首轮完整模板不再整段刷屏，折叠为可展开的详情块，完整上下文仍可见；
 * 无标签（旧格式 / 多轮精简）时整段作为主文本。 */
export function splitUserBlocks(blocks: AgentChatBlock[]): { main: string; folded: string | null } {
  const text = blocks
    .filter((b) => b.kind === 'text')
    .map((b) => (b as { kind: 'text'; text?: string }).text ?? '')
    .join('\n')
  const cleaned = stripSkillBlock(text)
  const m = cleaned.match(/<用户指令>\s*([\s\S]*?)\s*<\/用户指令>/)
  if (!m) return { main: cleaned.trim(), folded: null }
  const folded = cleaned.replace(m[0], '').trim()
  return { main: m[1].trim(), folded: folded || null }
}

export function isToolError(msg: AgentChatMessage): boolean {
  return msg.blocks.some((b) => b.kind === 'toolResult' && b.is_error)
}

export function toolCardName(msg: AgentChatMessage): string {
  for (const b of msg.blocks) {
    if (b.kind === 'toolResult') return b.tool_name
    if (b.kind === 'bash') return 'bash'
  }
  return msg.role
}

export function bashExitLabel(msg: AgentChatMessage): string {
  const b = msg.blocks.find((x) => x.kind === 'bash') as Extract<AgentChatBlock, { kind: 'bash' }> | undefined
  return b ? `exit ${b.exit_code ?? '?'}` : ''
}

export function toolCardBody(msg: AgentChatMessage): string {
  const parts: string[] = []
  for (const b of msg.blocks) {
    if (b.kind === 'toolResult') {
      parts.push(b.text)
    } else if (b.kind === 'bash') {
      parts.push(`$ ${b.command}`, b.output)
    }
  }
  return parts.filter((p) => p.trim()).join('\n')
}

export const TOOL_ARGS_DISPLAY_LIMIT = 50_000
const SUMMARY_SCAN_LIMIT = 2048

function collapseLine(s: string): string {
  return s.replace(/\s+/g, ' ').trim()
}

function truncateText(s: string, maxLen: number): string {
  return s.length > maxLen ? `${s.slice(0, maxLen)}…` : s
}

/** 仅扫描前 scanLimit 字符，取第一条非空行，避免对数 MB 输出全文 split/正则。 */
function firstNonEmptyLine(text: string, scanLimit = SUMMARY_SCAN_LIMIT): string {
  const limit = Math.min(text.length, scanLimit)
  let start = 0
  while (start < limit) {
    const nl = text.indexOf('\n', start)
    const end = nl === -1 || nl > limit ? limit : nl
    const line = collapseLine(text.slice(start, end))
    if (line) return line
    if (nl === -1) break
    start = nl + 1
  }
  return ''
}

function pickStringField(obj: Record<string, unknown>, keys: readonly string[]): string | null {
  for (const k of keys) {
    const v = obj[k]
    if (typeof v === 'string') {
      const cleaned = collapseLine(v.slice(0, SUMMARY_SCAN_LIMIT))
      if (cleaned) return cleaned
    }
  }
  return null
}

/** 参数是否存在实质内容（空串 / null / `{}` / `[]` 视为无参数，不渲染空折叠区）。 */
export function hasToolArgs(args: string): boolean {
  const trimmed = args.trim()
  if (!trimmed) return false
  if (trimmed.length > TOOL_ARGS_DISPLAY_LIMIT) return true
  try {
    const parsed: unknown = JSON.parse(trimmed)
    return hasParsedToolArgs(parsed)
  } catch {
    return true
  }
}

function hasParsedToolArgs(parsed: unknown): boolean {
  if (parsed === null) return false
  if (Array.isArray(parsed)) return parsed.length > 0
  if (typeof parsed === 'object') {
    return Object.keys(parsed as Record<string, unknown>).length > 0
  }
  return true
}

const GENERIC_ARG_KEYS = [
  'command',
  'cmd',
  'path',
  'file_path',
  'filePath',
  'file',
  'url',
  'query',
  'pattern',
  'name',
  'title',
  'id',
  'prompt',
  'message',
  'text',
] as const

function summarizeParsedArgs(name: string, parsed: unknown, rawTrimmed: string, maxLen: number): string {
  if (!hasParsedToolArgs(parsed)) return ''
  if (typeof parsed === 'object' && parsed !== null && !Array.isArray(parsed)) {
    const obj = parsed as Record<string, unknown>
    const keys = Object.keys(obj)
    const tool = name.trim().toLowerCase()
    let summary: string | null = null

    if (tool === 'bash' || tool === 'shell' || tool === 'run_command' || tool === 'execute') {
      summary = pickStringField(obj, ['command', 'cmd'])
    } else if (
      tool === 'read'
      || tool === 'write'
      || tool === 'edit'
      || tool === 'view'
      || tool === 'delete'
      || tool === 'read_file'
      || tool === 'write_file'
      || tool === 'edit_file'
    ) {
      summary = pickStringField(obj, ['path', 'file_path', 'filePath', 'file'])
    } else if (
      tool === 'grep'
      || tool === 'rg'
      || tool === 'search'
      || tool === 'find'
      || tool === 'glob'
    ) {
      const pat = pickStringField(obj, ['pattern', 'query', 'regex', 'glob'])
      const dir = pickStringField(obj, ['path', 'directory', 'dir'])
      if (pat && dir) summary = `${pat} · ${dir}`
      else summary = pat ?? dir
    } else if (tool === 'fetch' || tool === 'web_search' || tool === 'search_web' || tool === 'http' || tool === 'curl') {
      summary = pickStringField(obj, ['url', 'query'])
    }

    if (!summary) {
      summary = pickStringField(obj, GENERIC_ARG_KEYS)
    }
    if (!summary) {
      for (const k of keys) {
        const v = obj[k]
        if (typeof v === 'string') {
          const c = collapseLine(v.slice(0, SUMMARY_SCAN_LIMIT))
          if (c) {
            summary = `${k}: ${c}`
            break
          }
        } else if (typeof v === 'number' || typeof v === 'boolean') {
          summary = `${k}: ${String(v)}`
          break
        }
      }
    }
    return truncateText(summary ?? collapseLine(rawTrimmed.slice(0, SUMMARY_SCAN_LIMIT)), maxLen)
  }
  return truncateText(collapseLine(rawTrimmed.slice(0, SUMMARY_SCAN_LIMIT)), maxLen)
}

/** 提取工具调用的单行折叠摘要（按常见工具语义优先取关键参数，兜底取通用字段或紧凑 JSON）。 */
export function toolCallArgsSummary(name: string, args: string, maxLen = 80): string {
  const trimmed = args.trim()
  if (!trimmed) return ''
  if (trimmed.length > TOOL_ARGS_DISPLAY_LIMIT) {
    return truncateText(collapseLine(trimmed.slice(0, SUMMARY_SCAN_LIMIT)), maxLen)
  }
  try {
    const parsed: unknown = JSON.parse(trimmed)
    return summarizeParsedArgs(name, parsed, trimmed, maxLen)
  } catch {
    return truncateText(collapseLine(trimmed.slice(0, SUMMARY_SCAN_LIMIT)), maxLen)
  }
}

/** 展开区展示用的完整参数格式化：合法 JSON 缩进 2 格；超长 payload 限长保护主线程。 */
export function formatToolArgs(
  args: string,
  maxChars = TOOL_ARGS_DISPLAY_LIMIT,
): { text: string; truncated: boolean } {
  const trimmed = args.trim()
  if (!trimmed) return { text: '', truncated: false }
  // 超大原始串跳过 JSON.parse，避免巨型 base64 / 文件正文阻塞渲染线程
  if (trimmed.length > maxChars) {
    return { text: trimmed.slice(0, maxChars), truncated: true }
  }
  try {
    const parsed: unknown = JSON.parse(trimmed)
    const pretty = JSON.stringify(parsed, null, 2)
    if (pretty.length > maxChars) {
      return { text: pretty.slice(0, maxChars), truncated: true }
    }
    return { text: pretty, truncated: false }
  } catch {
    return { text: trimmed, truncated: false }
  }
}

export interface ToolCallDisplay {
  hasArgs: boolean
  summary: string
  titleSummary: string
  formattedText: string
  truncated: boolean
}

/** 单次解析同时产出工具调用的折叠摘要、title 与格式化全文，避免同帧重复 JSON.parse。 */
export function inspectToolCallArgs(
  name: string,
  args: string,
  maxChars = TOOL_ARGS_DISPLAY_LIMIT,
): ToolCallDisplay {
  const trimmed = args.trim()
  if (!trimmed) {
    return { hasArgs: false, summary: '', titleSummary: '', formattedText: '', truncated: false }
  }
  if (trimmed.length > maxChars) {
    const head = collapseLine(trimmed.slice(0, SUMMARY_SCAN_LIMIT))
    return {
      hasArgs: true,
      summary: truncateText(head, 80),
      titleSummary: truncateText(head, 200),
      formattedText: trimmed.slice(0, maxChars),
      truncated: true,
    }
  }
  try {
    const parsed: unknown = JSON.parse(trimmed)
    if (!hasParsedToolArgs(parsed)) {
      return { hasArgs: false, summary: '', titleSummary: '', formattedText: '', truncated: false }
    }
    const pretty = JSON.stringify(parsed, null, 2)
    const truncated = pretty.length > maxChars
    return {
      hasArgs: true,
      summary: summarizeParsedArgs(name, parsed, trimmed, 80),
      titleSummary: summarizeParsedArgs(name, parsed, trimmed, 200),
      formattedText: truncated ? pretty.slice(0, maxChars) : pretty,
      truncated,
    }
  } catch {
    const head = collapseLine(trimmed.slice(0, SUMMARY_SCAN_LIMIT))
    return {
      hasArgs: true,
      summary: truncateText(head, 80),
      titleSummary: truncateText(head, 200),
      formattedText: trimmed,
      truncated: false,
    }
  }
}

/** 提取工具结果 / 历史 bash 卡片的单行折叠摘要（bash 优先取命令，toolResult 取首条非空行）。 */
export function toolResultSummary(msg: AgentChatMessage, maxLen = 80): string {
  for (const b of msg.blocks) {
    if (b.kind === 'bash') {
      const cmd = collapseLine(b.command.slice(0, SUMMARY_SCAN_LIMIT))
      if (cmd) return truncateText(cmd, maxLen)
      const firstLine = firstNonEmptyLine(b.output)
      if (firstLine) return truncateText(firstLine, maxLen)
    } else if (b.kind === 'toolResult') {
      const firstLine = firstNonEmptyLine(b.text)
      if (firstLine) return truncateText(firstLine, maxLen)
    }
  }
  return ''
}

/** 提取助手消息可复制的 Markdown 文本（仅含 text 块，排除 thinking 与 toolCall 噪声）。 */
export function assistantCopyText(msg: AgentChatMessage): string {
  return msg.blocks
    .filter((b): b is Extract<AgentChatBlock, { kind: 'text' }> => b.kind === 'text')
    .map((b) => b.text)
    .filter((s) => s.trim().length > 0)
    .join('\n\n')
}

export function runEntities(run: AgentRunSummary | undefined): AgentEntityRefSeed[] {
  if (!run) return []
  try {
    return JSON.parse(run.entities) as AgentEntityRefSeed[]
  } catch {
    return []
  }
}

/** run 记录固化的模型选择（JSON 字符串；解析失败按「默认」处理）。 */
export function runModel(run: AgentRunSummary): AgentModelRef | null {
  if (!run.model) return null
  try {
    return JSON.parse(run.model) as AgentModelRef
  } catch {
    return null
  }
}

export function runModelLabel(run: AgentRunSummary, t: TranslateFn): string {
  const m = runModel(run)
  return m ? m.model_id : t('agent.run_model_default')
}

/** run 记录固化的本地文件附件（JSON 字符串数组；解析失败按无附件处理）。 */
export function runFiles(run: AgentRunSummary): string[] {
  if (!run.files) return []
  try {
    const parsed = JSON.parse(run.files) as unknown
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === 'string') : []
  } catch {
    return []
  }
}

/** 失败原因文案：run.error 形如 `err.agent.timeout|300`（i18n 键|参数）。 */
export function runErrorText(run: AgentRunSummary | undefined, t: TranslateFn): string | null {
  if (!run?.error) return null
  const [key, ...args] = run.error.split('|')
  const text = t(key, ...args)
  // i18n 未命中时 t() 原样返回 key：不渲染裸键
  return text === key ? null : text
}

/** 该 run 是否值得重试（非成功终态即终点不明：失败 / 超时 / 被取消 / 结果未知）。 */
export function canRetry(run: AgentRunSummary | undefined): boolean {
  if (!run) return false
  return run.status === 'failed' || run.status === 'timeout' || run.status === 'cancelled' || run.status === 'unknown'
}

export function runDurationText(run: AgentRunSummary, t: TranslateFn): string {
  if (!run.started_at || !run.finished_at) return '—'
  const start = new Date(run.started_at).getTime()
  const end = new Date(run.finished_at).getTime()
  if (!Number.isFinite(start) || !Number.isFinite(end)) return '—'
  const secs = Math.max(0, Math.round((end - start) / 1000))
  // 耗时文案走 i18n（避免英文界面漏中文）
  if (secs < 60) return t('agent.duration_secs', String(secs))
  const mins = Math.floor(secs / 60)
  if (mins < 60) return secs % 60 > 0 ? t('agent.duration_min_secs', String(mins), String(secs % 60)) : t('agent.duration_min', String(mins))
  return t('agent.duration_hour_min', String(Math.floor(mins / 60)), String(mins % 60))
}

/** 两个 RFC3339 时间是否在 60 秒窗内（run_id 直连与时间窗兜底的共同校验）。 */
export function timeAdjacent(a: string, b: string): boolean {
  const ta = new Date(a).getTime()
  const tb = new Date(b).getTime()
  return Number.isFinite(ta) && Number.isFinite(tb) && Math.abs(ta - tb) < 60_000
}

/** 成本微元 → 美元展示串。
 *  LLM 单次成本常在 1e-5 ~ 1e-1 美元区间，固定 2 位小数会全显示成 $0.00（信息量为零），
 *  固定 6 位又会让大额变得难读；故按量级自适应保留有效小数位。 */
export function formatCostUsd(micros: number): string {
  const usd = micros / 1e6
  if (usd >= 1) return usd.toFixed(2)
  if (usd >= 0.01) return usd.toFixed(4)
  return usd.toFixed(6)
}

/** 词元数/上下文窗口的紧凑展示（与 pi footer 的 `formatTokens` 逐档对齐，
 *  这样 relwatch 的 `1.0M` 与 pi 显示的窗口串一致）：
 *  950 → `950`；5200 → `5.2k`；116000 → `116k`；1000000 → `1.0M`。 */
export function formatTokenCount(count: number): string {
  if (!Number.isFinite(count) || count < 1000) return String(Math.round(count))
  if (count < 10_000) return `${(count / 1000).toFixed(1)}k`
  if (count < 1_000_000) return `${Math.round(count / 1000)}k`
  if (count < 10_000_000) return `${(count / 1_000_000).toFixed(1)}M`
  return `${Math.round(count / 1_000_000)}M`
}

/** 取错误的 i18n key（`err.*`），用于按错误类型分支而非比对翻译后的文案。
 *  InvokeI18nError 直接带 key；其余情况仅当原文就是未翻译的 err.* 键时返回。 */
export function errorKey(e: unknown): string | null {
  if (e instanceof InvokeI18nError) return e.key
  const raw = extractErrorMessage(e)
  return raw.startsWith('err.') ? raw.split('|')[0] : null
}
