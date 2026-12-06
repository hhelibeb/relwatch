import { computed, ref, type Ref } from 'vue'
import { sourceDisplayName, type Source } from '../api/sources'
import type { ReleaseInfo } from '../api/releases'
import type { AgentEntityRefSeed } from '../types/agent'
import { skillShortName } from '../utils'

// `@` 前须为串首或非 ASCII 字母/数字/`_`/`.`，与 `isSkillPrefixBoundary` 保持一致，避免邮箱或版本号后误弹菜单
export const SKILL_TRIGGER_RE = /(?:^|[^A-Za-z0-9_.])@([\w\-.\\/]*)$/
export const ENTITY_TRIGGER_RE = /\[\[([^\]]*)$/

const ASCII_PREFIX_BLOCK_RE = /[A-Za-z0-9_.]/
const SKILL_NAME_CHAR_RE = /[A-Za-z0-9_.-]/

function isSkillPrefixBoundary(ch: string | undefined): boolean {
  return !ch || !ASCII_PREFIX_BLOCK_RE.test(ch)
}

function isSkillSuffixBoundary(ch: string | undefined): boolean {
  return !ch || !SKILL_NAME_CHAR_RE.test(ch)
}

/**
 * 按与后端 `agent/refs.rs` 相同的边界规则，从正文中提取命中的已配置 Skill 路径（去重保序）。
 * 按短名长度降序匹配，防止 `skill1` 截断 `skill1-pro`，并跳过邮箱（如 `user@skill1.com`）。
 */
export function extractInlineSkills(text: string, allowedSkills?: string[] | null): string[] {
  if (!allowedSkills?.length || !text?.includes('@')) return []
  const candidates = allowedSkills
    .map((path) => ({ short: skillShortName(path), path }))
    .filter((c) => c.short.length > 0)
    .sort((a, b) => b.short.length - a.short.length)

  const found: string[] = []
  for (let i = 0; i < text.length; i++) {
    if (text[i] !== '@' || !isSkillPrefixBoundary(text[i - 1])) continue
    const afterAt = text.slice(i + 1)
    for (const c of candidates) {
      if (!afterAt.startsWith(c.short)) continue
      if (!isSkillSuffixBoundary(afterAt[c.short.length])) continue
      if (!found.includes(c.path)) found.push(c.path)
      break
    }
  }
  return found
}

/** 从正文中提取 `[[source:<id>]]` 与可选 `[[release:<id>]]` 引用（去重保序）。 */
export function extractInlineEntities(text: string, includeReleases = true): AgentEntityRefSeed[] {
  const found: AgentEntityRefSeed[] = []
  const re = /\[\[(source|release):(\d+)\]\]/g
  for (const m of text.matchAll(re)) {
    const kind = m[1] as 'source' | 'release'
    if (kind === 'release' && !includeReleases) continue
    const id = Number(m[2])
    if (!Number.isFinite(id)) continue
    if (!found.some((e) => e.kind === kind && e.id === id)) {
      found.push({ kind, id })
    }
  }
  return found
}

/** 从正文中精确移除指定 Skill 的 `@<shortName>` 引用（不误伤邮箱或同前缀长名）。 */
export function removeInlineSkillFromText(text: string, skillPath: string): string {
  const short = skillShortName(skillPath)
  if (!short || !text.includes('@')) return text
  let out = ''
  let i = 0
  while (i < text.length) {
    if (text[i] === '@' && isSkillPrefixBoundary(text[i - 1])) {
      const afterAt = text.slice(i + 1)
      if (afterAt.startsWith(short) && isSkillSuffixBoundary(afterAt[short.length])) {
        i += 1 + short.length
        if (text[i] === ' ' || text[i] === '\t') i += 1
        continue
      }
    }
    out += text[i]
    i += 1
  }
  return out
}

export function removeInlineEntityFromText(
  text: string,
  kind: 'source' | 'release',
  id: number,
): string {
  const pattern = new RegExp(`\\[\\[${kind}:${id}\\]\\][ \\t]?`, 'g')
  return text.replace(pattern, '')
}

/**
 * 提交前解析指令中的内联实体与 Skill 引用：
 * - 实体 `[[source:id]]` / `[[release:id]]` 提取进 `entities`，正文替换为可读标签 `监控源 #id` / `版本 #id`（不断句）；
 * - 若恰好命中 1 个 Skill 且 `@<shortName>` 位于句首（如 `@commit 帮我看看`），剥离句首标记并写入 `skillPath`；
 * - 若命中多个 Skill 或 `@<shortName>` 位于句中，完整保留正文顺序与分支条件；多 Skill 时 `skillPath = null`，交由后端注入路径清单。
 */
export function prepareSubmissionRefs(
  text: string,
  allowedSkills: string[],
  explicitSkillPath: string | null = null,
): {
  entities: AgentEntityRefSeed[]
  skills: string[]
  skillPath: string | null
  cleaned: string
} {
  const entities: AgentEntityRefSeed[] = []
  let cleaned = text.replace(
    /\[\[(source|release):(\d+)\]\]/g,
    (match, kind: string, rawId: string, offset: number, whole: string) => {
      const id = Number(rawId)
      const typedKind = kind as 'source' | 'release'
      if (!entities.some((e) => e.kind === typedKind && e.id === id)) {
        entities.push({ kind: typedKind, id })
      }
      const label = typedKind === 'source' ? `监控源 #${id}` : `版本 #${id}`
      const nextChar = whole[offset + match.length]
      // 与后端 refs.rs 保持一致：标签以数字结尾，紧跟 `@` 或 ASCII 字母/数字时补空格保住边界
      const needSpace = nextChar !== undefined && (nextChar === '@' || /[A-Za-z0-9]/.test(nextChar))
      return needSpace ? `${label} ` : label
    },
  )

  const inline = extractInlineSkills(cleaned, allowedSkills)
  const skills = [...inline]
  const hasUnmaterializedExplicit = Boolean(explicitSkillPath && !inline.includes(explicitSkillPath))
  if (hasUnmaterializedExplicit && explicitSkillPath) {
    skills.push(explicitSkillPath)
  }

  let skillPath: string | null = null
  if (skills.length === 1) {
    skillPath = skills[0]
    const short = skillShortName(skillPath)
    const trimmedStart = cleaned.trimStart()
    if (
      trimmedStart.startsWith(`@${short}`) &&
      isSkillSuffixBoundary(trimmedStart[1 + short.length])
    ) {
      cleaned = trimmedStart.slice(1 + short.length).replace(/^[ \t]+/, '')
    }
  } else if (skills.length > 1 && hasUnmaterializedExplicit && explicitSkillPath) {
    // 重试单 Skill 历史记录后又在正文追加了其他 @skill：多 Skill 走正文解析，需把原显式 Skill 材化进正文以防丢失
    const short = skillShortName(explicitSkillPath)
    const trimmed = cleaned.trim()
    cleaned = trimmed ? `@${short} ${trimmed}` : `@${short}`
  }

  return { entities, skills, skillPath, cleaned }
}

export function usePromptMentions(options: {
  instruction: Ref<string>
  textareaRef: Ref<HTMLTextAreaElement | null>
  skills: Ref<string[]>
  sources: Ref<Source[]>
  releases?: Ref<ReleaseInfo[]>
  includeReleases?: boolean
  onPickSkill?: (path: string) => void
  onPickEntity?: (kind: 'source' | 'release', id: number) => void
}) {
  const { instruction, textareaRef, skills, sources } = options
  const includeReleases = options.includeReleases ?? false
  const releases = options.releases ?? ref<ReleaseInfo[]>([])

  const showSkillMenu = ref(false)
  const skillQuery = ref('')
  const skillMenuIndex = ref(0)
  const showEntityMenu = ref(false)
  const entityQuery = ref('')
  const entityMenuIndex = ref(0)
  const activeTriggerRange = ref<{ start: number; end: number } | null>(null)

  const filteredSkills = computed(() => {
    const q = skillQuery.value.toLowerCase()
    return skills.value.filter(
      (s) => skillShortName(s).toLowerCase().includes(q) || s.toLowerCase().includes(q),
    )
  })

  const filteredSources = computed(() => {
    const q = entityQuery.value.toLowerCase()
    if (includeReleases && q.startsWith('r:')) return []
    const name = q.startsWith('s:') ? q.slice(2) : q
    return sources.value.filter((s) =>
      `${sourceDisplayName(s)} ${s.owner}/${s.repo} ${s.source_type} ${s.description ?? ''}`
        .toLowerCase()
        .includes(name),
    )
  })

  const filteredReleases = computed(() => {
    if (!includeReleases) return []
    const q = entityQuery.value.toLowerCase()
    if (q.startsWith('s:')) return []
    const name = q.startsWith('r:') ? q.slice(2) : q
    return releases.value
      .filter((r) =>
        `${r.owner}/${r.repo} ${r.tag_name} ${r.release_name} ${r.source_description ?? ''}`
          .toLowerCase()
          .includes(name),
      )
      .slice(0, 30)
  })

  const filteredSourcesCount = computed(() => filteredSources.value.length)
  const filteredReleasesCount = computed(() => filteredReleases.value.length)
  const entityMenuHasMatch = computed(
    () => filteredSourcesCount.value > 0 || filteredReleasesCount.value > 0,
  )

  const inlineSkills = computed(() => extractInlineSkills(instruction.value ?? '', skills.value ?? []))
  const inlineEntities = computed(() => extractInlineEntities(instruction.value ?? '', includeReleases))

  function closeMenus() {
    showSkillMenu.value = false
    showEntityMenu.value = false
    activeTriggerRange.value = null
  }

  function handleInput() {
    const el = textareaRef.value
    if (!el) return
    const cursor = el.selectionStart ?? el.value.length
    const before = el.value.slice(0, cursor)
    const skillMatch = before.match(SKILL_TRIGGER_RE)
    const entityMatch = before.match(ENTITY_TRIGGER_RE)
    if (skillMatch && !entityMatch) {
      skillQuery.value = skillMatch[1]
      skillMenuIndex.value = 0
      activeTriggerRange.value = { start: cursor - skillMatch[1].length - 1, end: cursor }
      showSkillMenu.value = true
      showEntityMenu.value = false
    } else if (entityMatch) {
      entityQuery.value = entityMatch[1]
      entityMenuIndex.value = 0
      activeTriggerRange.value = { start: cursor - entityMatch[1].length - 2, end: cursor }
      showEntityMenu.value = true
      showSkillMenu.value = false
    } else {
      closeMenus()
    }
  }

  function replaceTrigger(replacement: string) {
    const el = textareaRef.value
    if (!el) return
    const current = el.value
    const cursor = el.selectionStart ?? current.length
    const before = current.slice(0, cursor)
    const skillMatch = before.match(SKILL_TRIGGER_RE)
    const entityMatch = before.match(ENTITY_TRIGGER_RE)
    let start: number
    let end: number
    if (skillMatch && !entityMatch) {
      start = before.length - skillMatch[1].length - 1
      end = cursor
    } else if (entityMatch) {
      start = before.length - entityMatch[1].length - 2
      end = cursor
    } else if (activeTriggerRange.value) {
      start = Math.min(activeTriggerRange.value.start, current.length)
      end = Math.min(activeTriggerRange.value.end, current.length)
    } else {
      start = cursor
      end = cursor
    }
    // 若直接插入 `@skill`（例如点快捷按钮）且光标前紧贴非边界字符，自动前置空格以保证前后解析生效
    const needsLeadingSpace =
      replacement.startsWith('@') && start > 0 && !isSkillPrefixBoundary(current[start - 1])
    const inserted = needsLeadingSpace ? ` ${replacement}` : replacement
    const next = current.slice(0, start) + inserted + current.slice(end)
    el.value = next
    instruction.value = next
    activeTriggerRange.value = null
    const pos = start + inserted.length
    el.setSelectionRange(pos, pos)
    el.focus()
  }

  function pickSkill(path: string) {
    replaceTrigger(`@${skillShortName(path)} `)
    showSkillMenu.value = false
    options.onPickSkill?.(path)
  }

  function pickEntity(kind: 'source' | 'release', id: number) {
    replaceTrigger(`[[${kind}:${id}]] `)
    showEntityMenu.value = false
    options.onPickEntity?.(kind, id)
  }

  function openSkillMenu() {
    skillQuery.value = ''
    skillMenuIndex.value = 0
    activeTriggerRange.value = null
    showSkillMenu.value = true
    showEntityMenu.value = false
    textareaRef.value?.focus()
  }

  function openEntityMenu() {
    entityQuery.value = ''
    entityMenuIndex.value = 0
    activeTriggerRange.value = null
    showEntityMenu.value = true
    showSkillMenu.value = false
    textareaRef.value?.focus()
  }

  function removeInlineSkill(path: string) {
    instruction.value = removeInlineSkillFromText(instruction.value, path)
  }

  function removeInlineEntity(kind: 'source' | 'release', id: number) {
    instruction.value = removeInlineEntityFromText(instruction.value, kind, id)
  }

  /**
   * 处理打开菜单时的键盘导航。返回 true 表示事件已被消费，调用方不应再触发提交等默认动作。
   */
  function handleMenuKeydown(e: KeyboardEvent): boolean {
    if (e.isComposing) return false
    if (!showSkillMenu.value && !showEntityMenu.value) return false
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      closeMenus()
      return true
    }
    if (showSkillMenu.value) {
      const total = filteredSkills.value.length
      if (total === 0) {
        showSkillMenu.value = false
        return false
      }
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        skillMenuIndex.value = (skillMenuIndex.value + 1) % total
        return true
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        skillMenuIndex.value = (skillMenuIndex.value - 1 + total) % total
        return true
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault()
        const picked = filteredSkills.value[skillMenuIndex.value]
        if (picked) pickSkill(picked)
        return true
      }
      return true
    }
    if (showEntityMenu.value) {
      const total = filteredSourcesCount.value + filteredReleasesCount.value
      if (total === 0) {
        showEntityMenu.value = false
        return false
      }
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        entityMenuIndex.value = (entityMenuIndex.value + 1) % total
        return true
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        entityMenuIndex.value = (entityMenuIndex.value - 1 + total) % total
        return true
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault()
        const i = entityMenuIndex.value
        const srcCount = filteredSources.value.length
        if (i < srcCount) {
          const src = filteredSources.value[i]
          if (src) pickEntity('source', src.id)
        } else {
          const rel = filteredReleases.value[i - srcCount]
          if (rel) pickEntity('release', rel.id)
        }
        return true
      }
      return true
    }
    return false
  }

  return {
    showSkillMenu,
    skillQuery,
    skillMenuIndex,
    showEntityMenu,
    entityQuery,
    entityMenuIndex,
    filteredSkills,
    filteredSources,
    filteredReleases,
    filteredSourcesCount,
    filteredReleasesCount,
    entityMenuHasMatch,
    inlineSkills,
    inlineEntities,
    handleInput,
    replaceTrigger,
    pickSkill,
    pickEntity,
    openSkillMenu,
    openEntityMenu,
    closeMenus,
    removeInlineSkill,
    removeInlineEntity,
    handleMenuKeydown,
  }
}
