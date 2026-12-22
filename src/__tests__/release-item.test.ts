import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { enableAutoUnmount, shallowMount, mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import ReleaseItem from '../components/ReleaseItem.vue'
import ImageLightbox from '../components/common/ImageLightbox.vue'
import MarkdownContent from '../components/common/MarkdownContent.vue'
import { useUiStore } from '../stores/ui'
import { useSettingsStore } from '../stores/settings'
import { useCatalogStore } from '../stores/catalog'
import { useAgentStore } from '../stores/agent'
import { t, setLocale } from '../i18n'
import { formatDate, formatDateNoSeconds, formatDateShort, type AutoReadDetailMode } from '../utils'
import { createRelease } from './helpers'
import type { ReleaseInfo } from '../api/releases'

vi.mock('../api/releases', () => ({
  setNotificationState: vi.fn(),
  deleteRelease: vi.fn(),
  translateRelease: vi.fn(),
  setReleaseFlag: vi.fn(),
}))

vi.mock('../api/client', () => ({
  openReleaseUrl: vi.fn(),
  copyTextToClipboard: vi.fn(),
  copyImageToClipboard: vi.fn(),
}))


// 仅替换 formatDate（jsdom 无时区/本地化渲染）；isUnreadStatus/statusClass/statusLabel
// 必须引用 utils 真实实现——在本文件复制实现会让测试按旧语义放行
vi.mock('../utils', async importOriginal => {
  const actual = await importOriginal<typeof import('../utils')>()
  return {
    ...actual,
    formatDate: vi.fn(() => '2024-06-15'),
  }
})

// contextMenuBus 为纯内存模块，用真实实现（互斥关闭是菜单行为的一部分）
const { mockPopupContextMenu } = vi.hoisted(() => ({
  mockPopupContextMenu: vi.fn().mockResolvedValue(true),
}))
vi.mock('../composables/useAppContextMenu', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../composables/useAppContextMenu')>()
  return { ...actual, popupContextMenu: mockPopupContextMenu }
})

import { setNotificationState, deleteRelease, setReleaseFlag } from '../api/releases'
import { openReleaseUrl, copyTextToClipboard, copyImageToClipboard } from '../api/client'
import {
  closeAllContextMenus,
  invalidateTransientUi,
  isTransientUiInvalidated,
  endTransientUiInvalidation,
} from '../composables/contextMenuBus'
import type { AppMenuItem } from '../composables/useAppContextMenu'
import { findMenuItem, menuLabels, triggerMenuItem } from './helpers/contextMenuMock'

function lastContextMenuItems(): AppMenuItem[] {
  const call = mockPopupContextMenu.mock.calls.at(-1)
  return (call?.[0] ?? []) as AppMenuItem[]
}

interface ReleaseItemStoreOverrides {
  toast?: ReturnType<typeof vi.fn>
  showImportance?: boolean
  aiEnabled?: boolean
  agentEnabled?: boolean
  autoReadDetail?: AutoReadDetailMode
  openAgentWorkspace?: ReturnType<typeof vi.fn>
}

function applyReleaseItemStores(overrides: ReleaseItemStoreOverrides = {}) {
  const ui = useUiStore()
  if (overrides.toast) {
    vi.spyOn(ui, 'showToast').mockImplementation(overrides.toast as never)
  }
  const settingsStore = useSettingsStore()
  settingsStore.settings.auto_read_detail = overrides.autoReadDetail ?? 'open'
  if (overrides.showImportance !== undefined) {
    settingsStore.settings.show_importance = overrides.showImportance
  }
  if (overrides.aiEnabled !== undefined) {
    settingsStore.settings.deepseek_enabled = overrides.aiEnabled
    settingsStore.settings.deepseek_api_key_set = overrides.aiEnabled
  }
  if (overrides.agentEnabled !== undefined) {
    useCatalogStore().agentConfig = { enabled: overrides.agentEnabled } as never
  }
  if (overrides.openAgentWorkspace) {
    useAgentStore().bindPanelHandlers({ open: overrides.openAgentWorkspace as never, toggle: vi.fn() })
  }
}

function mountRelease(release: ReleaseInfo, overrides: ReleaseItemStoreOverrides = {}) {
  applyReleaseItemStores(overrides)
  return shallowMount(ReleaseItem, {
    props: { release },
    global: {
      stubs: {
        ReleaseStandardCardBody: false,
        ReleaseVideoCardBody: false,
        BaseTooltip: false,
      },
    },
  })
}

let lastAgentOpen: ReturnType<typeof vi.fn> | null = null
export function lastOpenAgentWorkspace() {
  return lastAgentOpen
}

function mountWithMenus(release: ReleaseInfo, aiEnabled = true, agentEnabled = false) {
  const openAgentWorkspace = vi.fn()
  lastAgentOpen = openAgentWorkspace
  applyReleaseItemStores({ aiEnabled, agentEnabled, openAgentWorkspace })
  return mount(ReleaseItem, {
    props: { release },
    global: {
      stubs: { MarkdownContent: true },
    },
  })
}

enableAutoUnmount(afterEach)

beforeEach(() => {
  vi.clearAllMocks()
  setLocale('zh-CN')
})

afterEach(() => {
  setLocale('zh-CN')
})

/**
 * ReleaseItem.vue 真实运行场景测试（真实 i18n 字典）：渲染、通知状态操作、
 * 右键菜单（含封面菜单与发送到 Agent）、内容预览、旗标操作。
 */
describe('ReleaseItem.vue — 渲染', () => {
  it('显示仓库名和标签名', () => {
    const wrapper = mountRelease(createRelease())

    expect(wrapper.text()).toContain('tauri-apps/tauri')
    expect(wrapper.text()).toContain('v2.0.0')
  })

  it('release_name 与 tag_name 不同时显示标题', () => {
    const wrapper = mountRelease(createRelease({ release_name: 'Tauri 2.0 Stable' }))

    expect(wrapper.text()).toContain('Tauri 2.0 Stable')
  })

  it('release_name 等于 tag_name 时不显示标题', () => {
    const wrapper = mountRelease(createRelease({ release_name: 'v2.0.0' }))

    expect(wrapper.find('.release-title').exists()).toBe(false)
  })

  // 卡片不再渲染「预发布」文字（版本号自身能看出，且占宽度）：仅保留
  // is-prerelease 类作样式/测试钩子，文本提示归详情弹窗
  it('预发布版打上 is-prerelease 类，但不渲染「预发布」文字', () => {
    const wrapper = mountRelease(createRelease({ prerelease: true }))

    expect(wrapper.find('.release-item').classes()).toContain('is-prerelease')
    expect(wrapper.find('.pre-release-badge').exists()).toBe(false)
    expect(wrapper.text()).not.toContain(t('release.prerelease'))
  })

  it('正式版不打 is-prerelease 类', () => {
    const wrapper = mountRelease(createRelease({ prerelease: false }))

    expect(wrapper.find('.release-item').classes()).not.toContain('is-prerelease')
  })

  it('snoozed 未到期时显示提醒时间，到期转为未读后不再显示过期时间', () => {
    const future = new Date(Date.now() + 86_400_000).toISOString()
    const active = mountRelease(createRelease({
      notification_status: 'snoozed',
      snooze_until: future,
    }))
    expect(active.text()).toContain(t('release.snooze_until', '2024-06-15'))
    expect(active.find('.release-item').classes()).not.toContain('is-unread')

    const expired = mountRelease(createRelease({
      notification_status: 'snoozed',
      snooze_until: '2025-06-10T00:00:00Z',
    }))
    expect(expired.find('.release-item').classes()).toContain('is-unread')
    expect(expired.text()).not.toContain(t('release.snooze_until', '2024-06-15'))
  })

  it('已读卡片静默隐藏 status-inline，未读卡片标记 is-unread', () => {
    const readCard = mountRelease(createRelease({ notification_status: 'clicked' }))
    expect(readCard.find('.release-item').classes()).toContain('is-read')
    expect(readCard.find('.status-inline').exists()).toBe(false)

    const unreadCard = mountRelease(createRelease({ notification_status: 'pending' }))
    expect(unreadCard.find('.release-item').classes()).toContain('is-unread')
    expect(unreadCard.find('.status-inline').exists()).toBe(true)
  })

  it('AI 摘要存在时渲染摘要行', () => {
    const wrapper = mountRelease(createRelease({ ai_summary: '修复了关键错误' }))

    expect(wrapper.find('.release-summary-text').exists()).toBe(true)
    expect(wrapper.text()).toContain('修复了关键错误')
  })

  it('无 AI 摘要时不显示摘要行', () => {
    const wrapper = mountRelease(createRelease({ ai_summary: null }))

    expect(wrapper.find('.release-summary-line').exists()).toBe(false)
  })
})

// 头部宽度不足时的信息取舍：宽度是零和的，所以「能不省略的不省略」+
// 「被省略的必须有冗余来源」两条规则要靠 DOM 约束住（样式见组件 @container）。
describe('ReleaseItem.vue — 长文本截断兜底', () => {
  it('发布时间渲染为 <time>，三档精度形态同时在 DOM 里（由 CSS 按卡片宽度切换）', () => {
    const release = createRelease({ published_at: '2026-09-24T14:10:21Z' })
    const wrapper = mountRelease(release)

    const time = wrapper.find('time.release-date')
    expect(time.exists()).toBe(true)
    // 机器可读语义不随显示精度变化
    expect(time.attributes('datetime')).toBe(release.published_at)
    expect(time.find('.release-date-full').text()).toBe(t('release.published_at', formatDate(release.published_at)))
    expect(time.find('.release-date-mid').text()).toBe(formatDateNoSeconds(release.published_at))
    expect(time.find('.release-date-short').text()).toBe(formatDateShort(release.published_at))
    // 中档必须带年份（宽度够用时用户要看到年）
    expect(formatDateNoSeconds(release.published_at)).toContain('2026')
  })

  it('整串发布时间带 title（指向完整值），紧凑档也能拿回年份', () => {
    const release = createRelease({ published_at: '2026-09-24T14:10:21Z' })
    const wrapper = mountRelease(release)

    expect(wrapper.find('time.release-date').attributes('title'))
      .toBe(t('release.published_at', formatDate(release.published_at)))
  })

  it('仓库名带 title（owner/repo），被省略时仍有完整值可取', () => {
    const wrapper = mountRelease(createRelease({ owner: 'example-org', repo: 'example-repo' }))

    expect(wrapper.find('.release-repo').attributes('title')).toBe('example-org/example-repo')
  })

  it('RSS 源卡片头部显示站点名称或域名，不拼接尾随斜杠与原始 Feed URL', () => {
    const withDesc = mountRelease(createRelease({
      source_type: 'rss',
      owner: 'https://example.com/feed.xml',
      repo: '',
      source_description: 'Example Tech Blog',
      tag_name: 'urn:uuid:123',
      release_name: 'New Article Title',
    }))
    expect(withDesc.find('.release-repo').text()).toBe('Example Tech Blog')
    expect(withDesc.find('.release-repo').attributes('title')).toBe('Example Tech Blog')
    expect(withDesc.find('.release-tag').exists()).toBe(false)
    expect(withDesc.find('.release-title').text()).toBe('New Article Title')

    const withoutDesc = mountRelease(createRelease({
      source_type: 'rss',
      owner: 'https://example.com/feed.xml',
      repo: '',
      source_description: null,
      tag_name: 'same-as-title',
      release_name: 'same-as-title',
    }))
    expect(withoutDesc.find('.release-repo').text()).toBe('example.com')
    expect(withoutDesc.find('.release-title').text()).toBe('same-as-title')
  })

  it('版本号带 title（tag_name）', () => {
    const wrapper = mountRelease(createRelease({ tag_name: 'dsh-v0.1.7-rc.2' }))

    expect(wrapper.find('.release-tag').attributes('title')).toBe('dsh-v0.1.7-rc.2')
  })

  it('HF 源自带元数据 tooltip 时不绑 title（避免两层提示叠在一起）', () => {
    const wrapper = mountRelease(createRelease({
      source_type: 'huggingface',
      tag_name: 'moonshotai/Kimi-K2',
      extra_metadata: JSON.stringify({ pipeline_tag: 'text-generation', downloads: 1200 }),
    }))

    expect(wrapper.find('.release-tag').attributes('title')).toBeUndefined()
  })

  it('HF 源无元数据 tooltip 时仍绑 title（不回退成无兜底）', () => {
    const wrapper = mountRelease(createRelease({
      source_type: 'huggingface',
      tag_name: 'moonshotai/Kimi-K2',
      extra_metadata: null,
    }))

    expect(wrapper.find('.release-tag').attributes('title')).toBe('moonshotai/Kimi-K2')
  })
})

describe('ReleaseItem.vue — 通知状态操作', () => {
  it('未读版本（pending）上显示 Ignore 按钮', () => {
    const wrapper = mountRelease(createRelease({ notification_status: 'pending' }))

    expect(wrapper.text()).toContain(t('release.ignore'))
  })

  it('已读版本（clicked）上显示 Snooze 按钮，无 Ignore', () => {
    const wrapper = mountRelease(createRelease({ notification_status: 'clicked' }))

    expect(wrapper.text()).toContain(t('release.snooze'))
    expect(wrapper.text()).not.toContain(t('release.ignore'))
  })

  it('已读版本（ignored）上显示 Snooze 按钮', () => {
    const wrapper = mountRelease(createRelease({ notification_status: 'ignored' }))

    expect(wrapper.text()).toContain(t('release.snooze'))
  })

  it('点击 Ignore 调用 setNotificationState("ignored")', async () => {
    vi.mocked(setNotificationState).mockResolvedValue(undefined)
    const wrapper = mountRelease(createRelease({ id: 10, notification_status: 'pending' }))

    await wrapper.find('.btn-danger-soft').trigger('click')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(setNotificationState).toHaveBeenCalledWith(10, 'ignored', undefined)
  })

  it('点击 Ignore 后 emit update', async () => {
    vi.mocked(setNotificationState).mockResolvedValue(undefined)
    const wrapper = mountRelease(createRelease({ id: 10, notification_status: 'pending' }))

    await wrapper.find('.btn-danger-soft').trigger('click')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(wrapper.emitted('update')).toBeTruthy()
  })

  it('状态更新失败时调用 Toast 报错', async () => {
    const toast = vi.fn()
    vi.mocked(setNotificationState).mockRejectedValue(new Error('err.network'))

    const wrapper = mountRelease(createRelease({ id: 10, notification_status: 'pending' }), { toast })

    await wrapper.find('.btn-danger-soft').trigger('click')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(toast).toHaveBeenCalledWith(expect.stringContaining(t('release.status_failed')))
  })

  it('未读版本点击链接 → 打开 URL + 设置 clicked + emit update', async () => {
    vi.mocked(setNotificationState).mockResolvedValue(undefined)
    vi.mocked(openReleaseUrl).mockResolvedValue(undefined)

    const wrapper = mountRelease(createRelease({
      id: 5,
      html_url: 'https://github.com/test/repo/releases/tag/v1.0.0',
      notification_status: 'pending',
    }))

    await wrapper.find('.release-link-action').trigger('click')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(openReleaseUrl).toHaveBeenCalledWith('https://github.com/test/repo/releases/tag/v1.0.0')
    expect(setNotificationState).toHaveBeenCalledWith(5, 'clicked')
    expect(wrapper.emitted('update')).toBeTruthy()
  })

  it('已读版本点击链接 → 只打开 URL，不设置状态', async () => {
    vi.mocked(openReleaseUrl).mockResolvedValue(undefined)

    const wrapper = mountRelease(createRelease({
      id: 6,
      html_url: 'https://github.com/test/repo/releases/tag/v1.0.0',
      notification_status: 'clicked',
    }))

    await wrapper.find('.release-link-action').trigger('click')

    expect(openReleaseUrl).toHaveBeenCalledWith('https://github.com/test/repo/releases/tag/v1.0.0')
    expect(setNotificationState).not.toHaveBeenCalled()
  })

  it('Snooze 按钮调用 setNotificationState("snoozed", 1440)', async () => {
    vi.mocked(setNotificationState).mockResolvedValue(undefined)
    const wrapper = mountRelease(createRelease({ id: 7, notification_status: 'clicked' }))

    const snoozeBtn = wrapper.findAll('button').find(b => b.text().includes(t('release.snooze')))
    expect(snoozeBtn).toBeTruthy()
    await snoozeBtn!.trigger('click')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(setNotificationState).toHaveBeenCalledWith(7, 'snoozed', 1440)
  })
})

describe('ReleaseItem.vue — contextMenuBus 集成', () => {
  it('挂载后瞬态提示可被总线统一关闭（真实 registerCloser 链路）', async () => {
    const wrapper = mountWithMenus(createRelease({ ai_summary: '很长的摘要内容'.repeat(50), body: '## Body' }))
    const el = wrapper.find('.release-summary-text')
    Object.defineProperty(el.element, 'scrollHeight', { value: 100, configurable: true })
    Object.defineProperty(el.element, 'clientHeight', { value: 40, configurable: true })

    await el.trigger('mouseenter', { clientX: 20, clientY: 30 })
    expect(document.body.querySelector('.release-summary-tooltip')).not.toBeNull()

    closeAllContextMenus()
    await nextTick()

    expect(document.body.querySelector('.release-summary-tooltip')).toBeNull()
  })
})

/**
 * 窗口隐藏到托盘（window.hide() = SW_HIDE）时 Chromium 不补 mouseleave，
 * 重新显示时又会重放隐藏前的 focus（实测：SW_HIDE → SW_SHOW 收到
 * WINDOW focus + target focus，不伴随鼠标事件）。
 * 这里用真实总线验证「失效期 + 统一清理」能挡住这条诈尸路径。
 */
describe('ReleaseItem.vue — 窗口隐藏/失焦后的瞬态层失效（真实总线）', () => {
  afterEach(() => {
    endTransientUiInvalidation()
  })

  function mountTruncatedSummary() {
    const wrapper = mountWithMenus(createRelease({ ai_summary: '很长的摘要内容'.repeat(50), body: '## Body' }))
    const el = wrapper.find('.release-summary-text')
    // jsdom 无布局引擎：手动造「文本被截断」的条件
    Object.defineProperty(el.element, 'scrollHeight', { value: 100, configurable: true })
    Object.defineProperty(el.element, 'clientHeight', { value: 40, configurable: true })
    el.element.getBoundingClientRect = vi.fn().mockReturnValue({ left: 100, bottom: 140 })
    return { wrapper, el }
  }

  it('invalidateTransientUi 关闭已打开提示并进入失效期', async () => {
    const { el } = mountTruncatedSummary()
    await el.trigger('mouseenter', { clientX: 20, clientY: 30 })
    expect(document.body.querySelector('.release-summary-tooltip')).not.toBeNull()

    invalidateTransientUi()
    await nextTick()

    expect(document.body.querySelector('.release-summary-tooltip')).toBeNull()
    expect(isTransientUiInvalidated()).toBe(true)
  })

  it('失效期内重放的 focus 不弹摘要提示', async () => {
    const { el } = mountTruncatedSummary()
    invalidateTransientUi()

    await el.trigger('focus')

    expect(document.body.querySelector('.release-summary-tooltip')).toBeNull()
  })

  it('失效期结束（用户真的动了手）后 focus 恢复正常', async () => {
    const { el } = mountTruncatedSummary()
    invalidateTransientUi()
    await el.trigger('focus')
    expect(document.body.querySelector('.release-summary-tooltip')).toBeNull()

    endTransientUiInvalidation()
    await el.trigger('focus')
    expect(document.body.querySelector('.release-summary-tooltip')).not.toBeNull()
  })

  it('总线清理一并清掉 HF 元数据提示（漏清的瞬态层会在窗口重开时复活）', async () => {
    const wrapper = mountWithMenus(createRelease({
      source_type: 'huggingface',
      tag_name: 'moonshotai/Kimi-K2',
      extra_metadata: JSON.stringify({ pipeline_tag: 'text-generation', downloads: 1200 }),
    }))

    await wrapper.find('.release-tag').trigger('mouseenter', { clientX: 10, clientY: 10 })
    expect(document.body.querySelector('.release-hf-tooltip')).not.toBeNull()

    closeAllContextMenus()
    await nextTick()

    expect(document.body.querySelector('.release-hf-tooltip')).toBeNull()
  })
})

describe('ReleaseItem.vue — 重要性样式', () => {
  it('ai_importance="大" → release-importance-high', () => {
    const wrapper = mountRelease(createRelease({ ai_importance: '大' }), { showImportance: true })

    expect(wrapper.find('.release-item').classes()).toContain('release-importance-high')
  })

  it('ai_importance="中" → release-importance-medium', () => {
    const wrapper = mountRelease(createRelease({ ai_importance: '中' }), { showImportance: true })

    expect(wrapper.find('.release-item').classes()).toContain('release-importance-medium')
  })

  it('ai_importance="小" → release-importance-low', () => {
    const wrapper = mountRelease(createRelease({ ai_importance: '小' }), { showImportance: true })

    expect(wrapper.find('.release-item').classes()).toContain('release-importance-low')
  })

  it('无重要性时不加重要性 class', () => {
    const wrapper = mountRelease(createRelease({ ai_importance: null }))

    const classes = wrapper.find('.release-item').classes()
    expect(classes).not.toContain('release-importance-high')
    expect(classes).not.toContain('release-importance-medium')
    expect(classes).not.toContain('release-importance-low')
  })
})

describe('ReleaseItem.vue — 点击链接标记时序（P0 #3）', () => {
  it('未读版本标记失败时不打开链接，并提示失败', async () => {
    const toast = vi.fn()
    vi.mocked(setNotificationState).mockRejectedValue(new Error('err.network'))
    vi.mocked(openReleaseUrl).mockResolvedValue(undefined)

    const wrapper = mountRelease(createRelease({ id: 5, notification_status: 'pending' }), {
      toast,
      autoReadDetail: 'open',
    })

    await wrapper.find('.release-link-action').trigger('click')
    await new Promise(r => setTimeout(r, 0))

    expect(setNotificationState).toHaveBeenCalledWith(5, 'clicked')
    // 标记失败 → 不应打开链接，避免“链接已开但列表仍显示未读”
    expect(openReleaseUrl).not.toHaveBeenCalled()
    expect(toast).toHaveBeenCalledWith(expect.stringContaining(t('release.status_failed')))
  })

  it('未读版本标记成功后才打开链接（调用顺序：先标记后打开）', async () => {
    vi.mocked(setNotificationState).mockResolvedValue(undefined)
    vi.mocked(openReleaseUrl).mockResolvedValue(undefined)

    const wrapper = mountRelease(createRelease({ id: 5, notification_status: 'pending' }))

    await wrapper.find('.release-link-action').trigger('click')
    await new Promise(r => setTimeout(r, 0))

    expect(setNotificationState).toHaveBeenCalledWith(5, 'clicked')
    expect(openReleaseUrl).toHaveBeenCalled()
    // 严格校验调用顺序：setNotificationState 必须早于 openReleaseUrl
    const stateOrder = vi.mocked(setNotificationState).mock.invocationCallOrder[0]
    const openOrder = vi.mocked(openReleaseUrl).mock.invocationCallOrder[0]
    expect(stateOrder).toBeLessThan(openOrder)
  })

  it('关闭自动已读档位（off）：打开链接但不改写通知状态', async () => {
    vi.mocked(openReleaseUrl).mockResolvedValue(undefined)

    const wrapper = mountRelease(createRelease({ id: 9, notification_status: 'pending' }), {
      autoReadDetail: 'off',
    })

    await wrapper.find('.release-link-action').trigger('click')
    await new Promise(r => setTimeout(r, 0))

    expect(setNotificationState).not.toHaveBeenCalled()
    expect(wrapper.emitted('update')).toBeFalsy()
    expect(openReleaseUrl).toHaveBeenCalled()
  })
})

describe('ReleaseItem.vue — 内容预览（摘要 > 译文 > 原文）', () => {
  it('有摘要时显示摘要行；有正文时同时显示「阅读全文」按钮', () => {
    const wrapper = mountRelease(createRelease({ ai_summary: '修复了关键错误', body: '## Full notes' }))

    expect(wrapper.find('.release-summary-text').exists()).toBe(true)
    expect(wrapper.find('.release-body-text').exists()).toBe(false)
    expect(wrapper.find('.release-expand-btn').exists()).toBe(true)
  })

  it('无摘要时优先显示译文预览', () => {
    const wrapper = mountRelease(createRelease({ body: '## Original', body_translated: '## 译文' }))

    expect(wrapper.find('.release-summary-line').exists()).toBe(false)
    expect(wrapper.find('.release-body-text').exists()).toBe(true)
    // shallowMount 下子组件为 stub，通过 props() 断言传入的预览内容
    expect((wrapper.findComponent(MarkdownContent).props() as { content: string }).content).toBe('## 译文')
  })

  it('无摘要无译文时显示原文预览', () => {
    const wrapper = mountRelease(createRelease({ body: '## Original' }))

    expect((wrapper.findComponent(MarkdownContent).props() as { content: string }).content).toBe('## Original')
  })

  it('无任何内容时不渲染内容区与「阅读全文」按钮', () => {
    const wrapper = mountRelease(createRelease())

    expect(wrapper.find('.release-content').exists()).toBe(false)
    expect(wrapper.find('.release-expand-btn').exists()).toBe(false)
  })

  it('只有摘要无正文时不显示「阅读全文」按钮', () => {
    const wrapper = mountRelease(createRelease({ ai_summary: '仅摘要' }))

    expect(wrapper.find('.release-summary-text').exists()).toBe(true)
    expect(wrapper.find('.release-expand-btn').exists()).toBe(false)
  })

  it('卡片不再渲染内容切换标签栏（切换集中在详情弹窗）', () => {
    const wrapper = mountRelease(createRelease({ ai_summary: '摘要', body: 'body', body_translated: '译文' }))

    expect(wrapper.find('.release-view-tabs').exists()).toBe(false)
  })
})

describe('ReleaseItem.vue — 打开详情弹窗', () => {
  it('点击正文预览 → emit open-detail（仅携带 release）', async () => {
    const release = createRelease({ id: 42, body: '## Body' })
    const wrapper = mountRelease(release)

    await wrapper.find('.release-body-text').trigger('click')

    const events = wrapper.emitted('open-detail')
    expect(events).toBeTruthy()
    expect(events![0]).toEqual([release])
  })

  it('摘要卡片点击「阅读全文」→ emit open-detail', async () => {
    const release = createRelease({ id: 43, ai_summary: '摘要', body: '## Body' })
    const wrapper = mountRelease(release)

    await wrapper.find('.release-expand-btn').trigger('click')

    expect(wrapper.emitted('open-detail')![0]).toEqual([release])
  })
})

describe('ReleaseItem.vue — 翻译入口（右键菜单）', () => {
  it('有原文无译文且 AI 启用时，右键菜单含「翻译」与「复制内容」', async () => {
    const wrapper = mountWithMenus(createRelease({ ai_summary: '摘要', body: '## Body' }))

    await wrapper.find('.release-summary-text').trigger('contextmenu')
    const labels = menuLabels(lastContextMenuItems())

    expect(labels).toContain(t('context.translate'))
    expect(labels).toContain(t('context.copy_content'))
  })

  it('已有译文时不提供「翻译」选项', async () => {
    const wrapper = mountWithMenus(createRelease({ ai_summary: '摘要', body: '## Body', body_translated: '译文' }))

    await wrapper.find('.release-summary-text').trigger('contextmenu')
    const labels = menuLabels(lastContextMenuItems())

    expect(labels).not.toContain(t('context.translate'))
  })

  it('无原文时不提供「翻译」选项', async () => {
    const wrapper = mountWithMenus(createRelease({ ai_summary: '仅摘要' }))

    await wrapper.find('.release-summary-text').trigger('contextmenu')
    const labels = menuLabels(lastContextMenuItems())

    expect(labels).not.toContain(t('context.translate'))
  })
})

describe('ReleaseItem.vue — 右键菜单 i18n 响应式（P1 #6）', () => {
  it('语言切换后右键菜单 label 实时更新（真实 setLocale）', async () => {
    const wrapper = mountWithMenus(createRelease({ ai_summary: '摘要', body: '## Body' }))

    await wrapper.find('.release-link-action').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).toEqual([
      t('release.read_full'),
      t('release.open_link'),
      t('context.copy_link'),
      t('release.mark_read'),
      t('release.ignore'),
      t('release.flag'),
      t('context.copy_content'),
      t('context.translate'),
      t('context.delete_release'),
    ])

    await wrapper.find('.release-flag-action').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).toEqual([
      t('release.flag_red'),
      t('release.flag_orange'),
      t('release.flag_yellow'),
      t('release.flag_green'),
      t('release.flag_blue'),
      t('release.flag_purple'),
    ])

    setLocale('en-US')
    await nextTick()

    await wrapper.find('.release-link-action').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).toEqual([
      'Read full note',
      'Open link',
      'Copy Link',
      'Mark as read',
      'Ignore',
      'Flag',
      'Copy Content',
      'Translate',
      'Delete Version',
    ])

    await wrapper.find('.release-flag-action').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).toEqual([
      'Red', 'Orange', 'Yellow', 'Green', 'Blue', 'Purple',
    ])
  })
})

describe('ReleaseItem.vue — 发送到 Agent', () => {
  it('Agent 启用时卡片右键菜单含「发送到 Agent」，点击唤起工作区并携带版本引用', async () => {
    const release = createRelease({ id: 7, ai_summary: '摘要', body: '## Body' })
    const wrapper = mountWithMenus(release, true, true)

    await wrapper.find('.release-item').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).toContain(t('agent.send_to'))

    await triggerMenuItem(lastContextMenuItems(), 'sendToAgent')
    expect(lastOpenAgentWorkspace()).toHaveBeenCalledWith({ entities: [{ kind: 'release', id: 7 }] })
  })

  it('多选态已勾选卡片右键触发 bulk-context-menu 而非单卡菜单', async () => {
    const release = createRelease({ id: 7 })
    applyReleaseItemStores({ aiEnabled: true, agentEnabled: true })
    const wrapper = mount(ReleaseItem, {
      props: { release, selectable: true, checked: true },
      global: { stubs: { MarkdownContent: true } },
    })

    await wrapper.find('.release-item').trigger('contextmenu')
    expect(wrapper.emitted('bulk-context-menu')).toHaveLength(1)
    expect(mockPopupContextMenu).not.toHaveBeenCalled()
  })
})

// ============ YouTube 源展示 ============

describe('ReleaseItem.vue — YouTube 源', () => {
  function ytRelease(overrides: Partial<ReleaseInfo> = {}): ReleaseInfo {
    return createRelease({
      source_type: 'youtube',
      owner: 'UCabcdefghijklmnopqrst',
      repo: '',
      tag_name: 'abc123',
      release_name: '一段很长的视频标题：用于验证长标题在两行内截断显示的效果测试',
      html_url: 'https://www.youtube.com/watch?v=abc123',
      extra_metadata: JSON.stringify({ kind: 'video', thumbnail: 'https://i.ytimg.com/vi/abc123/hqdefault.jpg' }),
      ...overrides,
    })
  }

  it('显示频道名而非 channel_id，且不显示 videoId 标签', () => {
    const wrapper = mountRelease(ytRelease({ source_description: '示例频道' }))
    expect(wrapper.text()).toContain('示例频道')
    expect(wrapper.text()).not.toContain('UCabcdefghijklmnopqrst')
    expect(wrapper.text()).not.toContain('abc123')
  })

  it('兼容旧版 "YouTube channel: " 前缀描述', () => {
    const wrapper = mountRelease(ytRelease({ source_description: 'YouTube channel: Videos' }))
    expect(wrapper.text()).toContain('Videos')
    expect(wrapper.text()).not.toContain('YouTube channel: Videos')
  })

  it('无频道名时回退 owner', () => {
    const wrapper = mountRelease(ytRelease({ source_description: null }))
    expect(wrapper.text()).toContain('UCabcdefghijklmnopqrst')
  })

  it('显示视频封面图与直播徽标', () => {
    const wrapper = mountRelease(ytRelease({ extra_metadata: JSON.stringify({ kind: 'live', thumbnail: 'https://i.ytimg.com/vi/abc123/mqdefault.jpg' }) }))
    const img = wrapper.find('img.yt-thumb')
    expect(img.exists()).toBe(true)
    // 封面经 media 网关（Rust 按代理设置下载），不再由浏览器直连远程图床；
    // 入库地址（mqdefault/hqdefault）只作兜底，展示层按 videoId 升级为 maxresdefault
    expect(img.attributes('src')).toBe(
      'http://media.localhost/' + encodeURIComponent('https://i.ytimg.com/vi/abc123/maxresdefault.jpg'),
    )
    // no-referrer：B 站 CDN（hdslb.com）对非 bilibili 域名 Referer 返回 403，封面必须裸 Referer 加载
    expect(img.attributes('referrerpolicy')).toBe('no-referrer')
    expect(wrapper.find('.yt-live-badge').exists()).toBe(true)
  })

  it('显示视频时长角标（ISO 8601 → MM:SS / H:MM:SS）', () => {
    // PT12M34S → 12:34
    const short = mountRelease(ytRelease({ extra_metadata: JSON.stringify({ kind: 'video', duration: 'PT12M34S' }) }))
    expect(short.find('.yt-duration-badge').exists()).toBe(true)
    expect(short.find('.yt-duration-badge').text()).toBe('12:34')
    // PT1H2M3S → 1:02:03
    const long = mountRelease(ytRelease({ extra_metadata: JSON.stringify({ kind: 'video', duration: 'PT1H2M3S' }) }))
    expect(long.find('.yt-duration-badge').text()).toBe('1:02:03')
  })

  it('无时长（RSS 模式）时不显示时长角标', () => {
    const wrapper = mountRelease(ytRelease({ extra_metadata: JSON.stringify({ kind: 'video', thumbnail: 'https://i.ytimg.com/vi/abc123/hqdefault.jpg' }) }))
    expect(wrapper.find('.yt-duration-badge').exists()).toBe(false)
  })

  it('视频标题使用两行截断样式', () => {
    const wrapper = mountRelease(ytRelease())
    expect(wrapper.find('.release-title-yt').exists()).toBe(true)
  })
})

// ============ YouTube B 站风格布局 ============

describe('ReleaseItem.vue — YouTube B 站风格布局', () => {
  function yt(overrides: Partial<ReleaseInfo> = {}) {
    return createRelease({
      source_type: 'youtube',
      owner: 'UCabcdefghijklmnopqrst',
      repo: '',
      tag_name: 'abc123',
      release_name: '视频标题',
      html_url: 'https://www.youtube.com/watch?v=abc123',
      source_description: '示例频道',
      body: '这是视频简介内容，用于测试阅读全文。',
      extra_metadata: JSON.stringify({ kind: 'video', thumbnail: 'https://i.ytimg.com/vi/abc123/hqdefault.jpg' }),
      ...overrides,
    })
  }

  it('左封面 + 右标题/简介的横排布局', () => {
    const wrapper = mountRelease(yt())
    const layout = wrapper.find('.yt-layout')
    expect(layout.exists()).toBe(true)
    // 封面按钮与信息区并存
    expect(layout.find('.yt-thumb-btn').exists()).toBe(true)
    expect(layout.find('.yt-info').exists()).toBe(true)
    // 标题在信息区
    expect(layout.find('.yt-info .release-title-yt').text()).toBe('视频标题')
    // 简介在信息区且可点击
    expect(layout.find('.yt-info .yt-desc').exists()).toBe(true)
  })

  it('点击简介或阅读全文打开详情弹窗', async () => {
    const wrapper = mountRelease(yt())
    await wrapper.find('.yt-info .yt-desc').trigger('click')
    expect(wrapper.emitted('open-detail')).toBeTruthy()
  })

  it('无简介时只显示封面，无阅读全文按钮', () => {
    const wrapper = mountRelease(yt({ body: null }))
    const layout = wrapper.find('.yt-layout')
    expect(layout.find('.yt-thumb-btn').exists()).toBe(true)
    expect(layout.find('.yt-desc').exists()).toBe(false)
    expect(wrapper.find('.release-expand-btn').exists()).toBe(false)
  })

  it('播放量与阅读全文按钮同行（底部行，不额外占行）', async () => {
    const wrapper = mountRelease(yt({ extra_metadata: JSON.stringify({ kind: 'video', view_count: 1234567 }) }))
    const footer = wrapper.find('.yt-footer-row')
    expect(footer.exists()).toBe(true)
    // 标题独占标题行，播放量不挤占标题空间
    expect(wrapper.find('.yt-title-row').exists()).toBe(false)
    expect(wrapper.find('.release-title-yt').exists()).toBe(true)
    // 播放量与按钮在同一底部行
    expect(footer.find('.yt-view-count').exists()).toBe(true)
    expect(footer.find('.release-expand-btn').exists()).toBe(true)
    // 中文环境：1234567 → 123.5万，渲染真实 i18n 文案
    expect(footer.find('.yt-view-count').text()).toBe(t('release.yt_views', '123.5万'))
  })

  it('无播放量（YouTube RSS 模式）时底部行只有阅读全文按钮', () => {
    const wrapper = mountRelease(yt())
    expect(wrapper.find('.yt-view-count').exists()).toBe(false)
    // 按钮仍存在（左对齐，不因缺播放量丢失）
    expect(wrapper.find('.yt-footer-row .release-expand-btn').exists()).toBe(true)
  })

  it('B 站播放量同样显示在底部行', async () => {
    const wrapper = mountRelease(createRelease({
      source_type: 'bilibili',
      owner: '12345678',
      repo: '',
      tag_name: 'BV1xx',
      release_name: 'B 站视频',
      html_url: 'https://www.bilibili.com/video/BV1xx',
      source_description: '某UP主',
      extra_metadata: JSON.stringify({ kind: 'video', view_count: 99999999 }),
    }))
    const view = wrapper.find('.yt-view-count')
    expect(view.exists()).toBe(true)
    // 中文环境：99999999 → 1亿，渲染真实 i18n 文案
    expect(view.text()).toBe(t('release.yt_views', '1亿'))
  })

  it('http 封面自动升级为 https（兼容 CSP img-src 限制与 B 站旧数据）并经 media 网关', () => {
    const wrapper = mountRelease(yt({
      source_type: 'bilibili',
      tag_name: 'BV1xx',
      extra_metadata: JSON.stringify({ kind: 'video', thumbnail: 'http://i0.hdslb.com/bfs/archive/abc.jpg' }),
    }))
    const img = wrapper.find('img.yt-thumb')
    expect(img.exists()).toBe(true)
    expect(img.attributes('src')).toBe(
      'http://media.localhost/' + encodeURIComponent('https://i0.hdslb.com/bfs/archive/abc.jpg'),
    )
  })

  // YouTube 封面的可取值由 videoId 决定：入库的低清地址（RSS hqdefault / API medium）
  // 只作兜底，展示层直接取 maxresdefault
  it('YouTube 封面按 videoId 取 maxresdefault', () => {
    const wrapper = mountRelease(yt())
    expect(wrapper.find('img.yt-thumb').attributes('src')).toBe(
      'http://media.localhost/' + encodeURIComponent('https://i.ytimg.com/vi/abc123/maxresdefault.jpg'),
    )
  })

  it('tag_name 不是合法 videoId 时退回入库封面地址', () => {
    const wrapper = mountRelease(yt({ tag_name: 'v1' }))
    expect(wrapper.find('img.yt-thumb').attributes('src')).toBe(
      'http://media.localhost/' + encodeURIComponent('https://i.ytimg.com/vi/abc123/hqdefault.jpg'),
    )
  })

  it('入库已是 standard 档（sddefault，后端已选最高档）时不再拼 maxres', () => {
    const wrapper = mountRelease(yt({
      extra_metadata: JSON.stringify({ kind: 'video', thumbnail: 'https://i.ytimg.com/vi/abc123/sddefault.jpg' }),
    }))
    expect(wrapper.find('img.yt-thumb').attributes('src')).toBe(
      'http://media.localhost/' + encodeURIComponent('https://i.ytimg.com/vi/abc123/sddefault.jpg'),
    )
  })

  // ===== 视频封面右键菜单 =====
  // 封面专属操作只挂在「右键封面」这一入口上；卡片其它位置右键菜单形态不变

  const COVER_URL = 'https://i.ytimg.com/vi/abc123/hqdefault.jpg'

  function mountCoverMenu(release: ReleaseInfo) {
    const showToast = vi.fn()
    const openAgentWorkspace = vi.fn()
    lastAgentOpen = openAgentWorkspace
    applyReleaseItemStores({
      toast: showToast,
      aiEnabled: true,
      agentEnabled: false,
      openAgentWorkspace,
    })
    const wrapper = mount(ReleaseItem, {
      props: { release },
      global: {
        stubs: { MarkdownContent: true },
      },
    })
    return { wrapper, showToast }
  }

  it('入库无封面但 tag_name 合法时，仍能看到封面且保留封面菜单项', async () => {
    const { wrapper } = mountCoverMenu(yt({ extra_metadata: JSON.stringify({ kind: 'video' }) }))

    expect(wrapper.find('img.yt-thumb').attributes('src')).toBe(
      'http://media.localhost/' + encodeURIComponent('https://i.ytimg.com/vi/abc123/maxresdefault.jpg'),
    )

    await wrapper.find('.yt-thumb-btn').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).toContain(t('context.open_cover_image'))
  })

  it('右键封面时菜单追加「打开封面图片 / 复制封面图片 / 复制封面图片链接」', async () => {
    const { wrapper } = mountCoverMenu(yt())

    await wrapper.find('.yt-thumb-btn').trigger('contextmenu')

    const labels = menuLabels(lastContextMenuItems())
    expect(labels).toContain(t('context.open_cover_image'))
    expect(labels).toContain(t('context.copy_cover_image'))
    expect(labels).toContain(t('context.copy_cover_image_link'))
    expect(labels).toContain(t('context.delete_release'))
  })

  it('右键卡片其它位置（链接按钮）不含封面项', async () => {
    const { wrapper } = mountCoverMenu(yt())

    await wrapper.find('.release-link-action').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).not.toContain(t('context.copy_cover_image'))

    await wrapper.find('.yt-thumb-btn').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).toContain(t('context.copy_cover_image'))
    await wrapper.find('.release-link-action').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).not.toContain(t('context.copy_cover_image'))
  })

  it('「复制封面图片」用未经 media 网关改写的原始封面地址写入剪贴板', async () => {
    const { wrapper, showToast } = mountCoverMenu(yt())

    await wrapper.find('.yt-thumb-btn').trigger('contextmenu')
    await triggerMenuItem(lastContextMenuItems(), 'copyCoverImage')

    expect(copyImageToClipboard).toHaveBeenCalledWith(COVER_URL)
    expect(openReleaseUrl).not.toHaveBeenCalled()
    await nextTick()
    expect(showToast).toHaveBeenCalledWith(t('release.copied'))
  })

  it('复制封面图片失败时提示复制失败', async () => {
    vi.mocked(copyImageToClipboard).mockRejectedValueOnce(new Error('boom'))
    const { wrapper, showToast } = mountCoverMenu(yt())

    await wrapper.find('.yt-thumb-btn').trigger('contextmenu')
    await triggerMenuItem(lastContextMenuItems(), 'copyCoverImage')
    await nextTick()

    expect(showToast).toHaveBeenCalledWith(t('release.copy_image_failed') + 'boom')
  })

  it('「复制封面图片链接」复制原始封面 URL', async () => {
    const { wrapper } = mountCoverMenu(yt())

    await wrapper.find('.yt-thumb-btn').trigger('contextmenu')
    await triggerMenuItem(lastContextMenuItems(), 'copyCoverLink')

    expect(copyTextToClipboard).toHaveBeenCalledWith(COVER_URL)
  })

  it('「打开封面图片」走内置查看器，不再交给系统浏览器', async () => {
    const { wrapper } = mountCoverMenu(yt())

    await wrapper.find('.yt-thumb-btn').trigger('contextmenu')
    await triggerMenuItem(lastContextMenuItems(), 'openCoverImage')
    await nextTick()

    const lightbox = wrapper.findComponent(ImageLightbox)
    expect(lightbox.exists()).toBe(true)
    expect(lightbox.props()).toMatchObject({
      src: 'http://media.localhost/' + encodeURIComponent('https://i.ytimg.com/vi/abc123/maxresdefault.jpg'),
      originalUrl: COVER_URL,
    })
    expect(openReleaseUrl).not.toHaveBeenCalled()

    lightbox.vm.$emit('close')
    await nextTick()
    expect(wrapper.findComponent(ImageLightbox).exists()).toBe(false)
  })
})

describe('ReleaseItem.vue — 摘要截断测量（窗口缩放回归）', () => {
  // 伪布局引擎：每行 10 字符、每字符 10px、最多渲染 3 行（模拟 -webkit-line-clamp: 3，
  // 超出部分不渲染；clamp 生效时第三行尾部被省略号占据，文本少渲染 1 字符）。
  // 模拟真实浏览器的关键行为：setEnd 偏移超过文本节点长度时抛 IndexSizeError。
  const CHARS_PER_LINE = 10
  const CHAR_W = 10
  const MAX_LINES = 3
  const CLAMP_RENDER_LIMIT = MAX_LINES * CHARS_PER_LINE - 1
  const BTN_W = 62 // 模拟「阅读全文」按钮真实宽度（jsdom 中 getBoundingClientRect 恒为 0）

  function createFakeRange() {
    let start = 0
    let end = 0
    let len = 0
    return {
      setStart(_node: Node, offset: number) { start = offset },
      setEnd(node: Node, offset: number) {
        len = node.textContent?.length ?? 0
        if (offset > len) throw new DOMException('Index or size is out of bounds', 'IndexSizeError')
        end = offset
      },
      getClientRects() {
        const cap = len > MAX_LINES * CHARS_PER_LINE ? CLAMP_RENDER_LIMIT : len
        const effEnd = Math.min(end, cap)
        if (effEnd <= start) return []
        const firstLine = Math.floor(start / CHARS_PER_LINE)
        const lastLine = Math.floor((effEnd - 1) / CHARS_PER_LINE)
        const rects: { width: number }[] = []
        for (let line = firstLine; line <= lastLine; line++) {
          const lineStart = Math.max(start, line * CHARS_PER_LINE)
          const lineEnd = Math.min(effEnd, (line + 1) * CHARS_PER_LINE)
          rects.push({ width: (lineEnd - lineStart) * CHAR_W })
        }
        return rects
      },
    }
  }

  function setClientWidth(el: Element, w: number) {
    Object.defineProperty(el, 'clientWidth', { configurable: true, value: w })
  }

  function nextFrame() {
    return new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
  }

  it('窗口缩窄触发截断后，重复测量不会在两态间振荡（按钮闪现/盖字回归）', async () => {    let roCallback: (() => void) | null = null
    class FakeResizeObserver {
      constructor(cb: () => void) { roCallback = cb }
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', FakeResizeObserver)
    vi.spyOn(document, 'createRange').mockImplementation(createFakeRange as unknown as () => Range)

    try {
      // 35 字符 → 伪布局下 4 行，需要截断
      const wrapper = mountRelease(createRelease({ ai_summary: 'a'.repeat(35), body: '## Body' }))
      await nextTick()

      const line = () => wrapper.find('.release-summary-line')
      const textEl = () => wrapper.find('.release-summary-text').element as HTMLElement
      expect(line().exists()).toBe(true)
      expect(roCallback).toBeTruthy()
      // 按钮宽度 stub 为 62px（avail = 行宽 - 62 - 8）
      Object.defineProperty(wrapper.find('.release-expand-btn').element, 'getBoundingClientRect', {
        configurable: true,
        value: () => ({ width: BTN_W }),
      })

      // jsdom 无布局：初始测量 clientWidth=0 → 回退「按钮独立成行」
      expect(line().classes()).not.toContain('has-third-line')

      // 模拟窗口缩窄到行宽 100：触发 RO → 截断生效，按钮悬浮第三行右侧
      // avail = 100 - 62 - 8 = 30 → 第三行最多再放 3 字符（20~22）
      setClientWidth(textEl(), 100)
      roCallback!()
      await nextFrame()
      await nextTick()
      expect(line().classes()).toContain('has-third-line')
      expect(textEl().textContent).toBe('a'.repeat(23) + '…')

      // 宽度未变时 RO 回调被守卫跳过，状态保持稳定（不随高度变化反复重测）
      roCallback!()
      await nextFrame()
      await nextTick()
      expect(line().classes()).toContain('has-third-line')
      expect(textEl().textContent).toBe('a'.repeat(23) + '…')

      // 继续缩窄到 92：此时 DOM 渲染的是截断文本，再次测量必须基于完整文本。
      // 回归点：克隆若带走截断文本，setEnd 越界抛异常 → catch 重置 → has-third-line 丢失
      // avail = 92 - 62 - 8 = 22 → 第三行最多再放 2 字符（20~21）
      setClientWidth(textEl(), 92)
      roCallback!()
      await nextFrame()
      await nextTick()
      expect(line().classes()).toContain('has-third-line')
      expect(textEl().textContent).toBe('a'.repeat(22) + '…')
    } finally {
      vi.unstubAllGlobals()
      vi.restoreAllMocks()
    }
  })

  it('4 行以上摘要：截断点必须落在第 3 行内（「阅读全文」不再压住第三行）', async () => {
    // 回归点：真实浏览器里被 -webkit-line-clamp 裁掉的行仍会出现在 range.getClientRects()
    // 中，且第 4 行行首宽度会回落到 ~0。二分的上界不夹在第 3 行内时，谓词不再单调，
    // 截断点会落到第 4 行以后——渲染成 3 行满行文本 + 悬浮按钮压在第三行末尾。
    // 这里用「无行数上限」的伪布局模拟真实浏览器的测量结果。
    let roCallback: (() => void) | null = null
    class FakeResizeObserver {
      constructor(cb: () => void) { roCallback = cb }
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', FakeResizeObserver)
    vi.spyOn(document, 'createRange').mockImplementation((() => {
      let start = 0
      let end = 0
      let len = 0
      return {
        setStart(_node: Node, offset: number) { start = offset },
        setEnd(node: Node, offset: number) {
          len = node.textContent?.length ?? 0
          if (offset > len) throw new DOMException('out of bounds', 'IndexSizeError')
          end = offset
        },
        getClientRects() {
          if (end <= start) return []
          const rects: { width: number }[] = []
          const firstLine = Math.floor(start / CHARS_PER_LINE)
          const lastLine = Math.floor((end - 1) / CHARS_PER_LINE)
          for (let line = firstLine; line <= lastLine; line++) {
            const from = Math.max(start, line * CHARS_PER_LINE)
            const to = Math.min(end, (line + 1) * CHARS_PER_LINE)
            rects.push({ width: (to - from) * CHAR_W })
          }
          return rects
        },
      }
    }) as unknown as () => Range)

    try {
      // 60 字符 → 伪布局下 6 行；行宽 100、按钮 62 → 第三行可用宽 30
      const wrapper = mountRelease(createRelease({ ai_summary: 'a'.repeat(60), body: '## Body' }))
      await nextTick()
      const textEl = wrapper.find('.release-summary-text').element as HTMLElement
      Object.defineProperty(wrapper.find('.release-expand-btn').element, 'getBoundingClientRect', {
        configurable: true,
        value: () => ({ width: BTN_W }),
      })

      setClientWidth(textEl, 100)
      roCallback!()
      await nextFrame()
      await nextTick()

      const shown = textEl.textContent ?? ''
      expect(shown.endsWith('…')).toBe(true)
      // 含省略号的显示文本不得超出 3 行（每行 10 字符）；旧实现会切到 54 字符（6 行）
      expect(shown.length).toBeLessThanOrEqual(MAX_LINES * CHARS_PER_LINE)
    } finally {
      vi.unstubAllGlobals()
      vi.restoreAllMocks()
    }
  })

  it('4 行以上且第三行很短（硬换行 / 长 token 折行）时仍要截断，不能误判「无需截断」', async () => {
    // 回归点：早退分支是「第三行就是全文末尾且放得下」。只看宽度不看 rect 数时，
    // 「第三行很短但后面还有第 4/5 行」会被当成无需截断 —— 此时 hasThirdLine 已为 true、
    // 按钮已悬浮在第三行右侧，却没有对应的截断文本。
    const LINE_ENDS = [10, 20, 23, 33, 43]

    function fakeRects(start: number, end: number) {
      if (end <= start) return []
      const rects: { width: number }[] = []
      let lineStart = 0
      for (const lineEnd of LINE_ENDS) {
        const from = Math.max(start, lineStart)
        const to = Math.min(end, lineEnd)
        if (to > from) rects.push({ width: (to - from) * CHAR_W })
        lineStart = lineEnd
        if (lineStart >= end) break
      }
      return rects
    }

    let roCallback: (() => void) | null = null
    class FakeResizeObserver {
      constructor(cb: () => void) { roCallback = cb }
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', FakeResizeObserver)
    vi.spyOn(document, 'createRange').mockImplementation((() => {
      let start = 0
      let end = 0
      let len = 0
      return {
        setStart(_node: Node, offset: number) { start = offset },
        setEnd(node: Node, offset: number) {
          len = node.textContent?.length ?? 0
          if (offset > len) throw new DOMException('out of bounds', 'IndexSizeError')
          end = offset
        },
        getClientRects() { return fakeRects(start, end) },
      }
    }) as unknown as () => Range)

    try {
      const wrapper = mountRelease(createRelease({ ai_summary: 'a'.repeat(43), body: '## Body' }))
      await nextTick()
      const textEl = wrapper.find('.release-summary-text').element as HTMLElement
      Object.defineProperty(wrapper.find('.release-expand-btn').element, 'getBoundingClientRect', {
        configurable: true,
        value: () => ({ width: BTN_W }),
      })

      setClientWidth(textEl, 100) // avail = 100 - 62 - 8 = 30，恰好等于第三行宽度
      roCallback!()
      await nextFrame()
      await nextTick()

      // 第三行宽 30px 恰好放得下，但后面还有两行：必须仍有手动截断（3 行内 + 省略号）
      const shown = textEl.textContent ?? ''
      expect(shown.endsWith('…')).toBe(true)
      expect(shown.length).toBeLessThanOrEqual(LINE_ENDS[2] + 1) // 3 行字符 + 省略号
    } finally {
      vi.unstubAllGlobals()
      vi.restoreAllMocks()
    }
  })
})

describe('ReleaseItem.vue — 旗标操作', () => {
  it('未标记卡片不渲染旗标贴纸，已标记渲染', () => {
    expect(mountRelease(createRelease({ flag: 0 })).find('.release-flag-chip').exists()).toBe(false)
    expect(mountRelease(createRelease({ flag: 2 })).find('.release-flag-chip').exists()).toBe(true)
  })

  it('点击旗标按钮：未标记 → 落默认旗标（红 = 1）', async () => {
    vi.mocked(setReleaseFlag).mockResolvedValue(undefined)
    const wrapper = mountRelease(createRelease({ id: 10, flag: 0 }))

    await wrapper.find('.release-flag-action').trigger('click')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(setReleaseFlag).toHaveBeenCalledWith(10, 1)
    expect(wrapper.emitted('update')).toBeTruthy()
  })

  it('点击旗标按钮：已标记（不论颜色）→ 清除（0）', async () => {
    vi.mocked(setReleaseFlag).mockResolvedValue(undefined)
    const wrapper = mountRelease(createRelease({ id: 10, flag: 3 }))

    await wrapper.find('.release-flag-action').trigger('click')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(setReleaseFlag).toHaveBeenCalledWith(10, 0)
  })

  it('写库失败时 toast 提示（携带后端错误信息，err.* 已翻译）', async () => {
    const toast = vi.fn()
    vi.mocked(setReleaseFlag).mockRejectedValue(new Error('err.release_flag_invalid|9'))

    const wrapper = mountRelease(createRelease({ id: 10, flag: 0 }), { toast })

    await wrapper.find('.release-flag-action').trigger('click')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(toast).toHaveBeenCalledWith(expect.stringContaining(t('release.flag_failed')))
  })

  it('右键旗标按钮弹出原生颜色菜单，点击颜色项 → setReleaseFlag(id, n)', async () => {
    vi.mocked(setReleaseFlag).mockResolvedValue(undefined)
    const wrapper = mountWithMenus(createRelease({ id: 11 }))

    await wrapper.find('.release-flag-action').trigger('contextmenu')
    await triggerMenuItem(lastContextMenuItems(), 'flag-3')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(setReleaseFlag).toHaveBeenCalledWith(11, 3)
    expect(wrapper.emitted('update')).toBeTruthy()
  })

  it('键盘唤出旗标颜色菜单：ArrowDown / Shift+F10 / 应用键均可，定位到按钮下方并可执行操作', async () => {
    vi.mocked(setReleaseFlag).mockResolvedValue(undefined)
    const wrapper = mountWithMenus(createRelease({ id: 12, flag: 3 }))
    const flagBtn = wrapper.find('.release-flag-action')

    await flagBtn.trigger('keydown', { key: 'ArrowDown' })
    expect(findMenuItem(lastContextMenuItems(), 'flag-clear')).toBeTruthy()
    expect(mockPopupContextMenu.mock.calls.at(-1)?.[1]).toMatchObject({
      position: { x: 0, y: 4 },
    })

    await triggerMenuItem(lastContextMenuItems(), 'flag-clear')
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(setReleaseFlag).toHaveBeenCalledWith(12, 0)

    await flagBtn.trigger('keydown', { key: 'F10', shiftKey: true })
    expect(menuLabels(lastContextMenuItems())).toHaveLength(7)

    await triggerMenuItem(lastContextMenuItems(), 'flag-1')
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(setReleaseFlag).toHaveBeenCalledWith(12, 1)
  })

  it('已标记时旗标菜单追加「取消旗标」项，点击清除', async () => {
    vi.mocked(setReleaseFlag).mockResolvedValue(undefined)
    const wrapper = mountWithMenus(createRelease({ id: 11, flag: 5 }))

    await wrapper.find('.release-flag-action').trigger('contextmenu')
    expect(menuLabels(lastContextMenuItems())).toContain(t('release.flag_clear'))

    await triggerMenuItem(lastContextMenuItems(), 'flag-clear')
    await new Promise(resolve => setTimeout(resolve, 0))

    expect(setReleaseFlag).toHaveBeenCalledWith(11, 0)
  })
})
