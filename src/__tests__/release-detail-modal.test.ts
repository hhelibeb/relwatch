import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { nextTick, reactive } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import ReleaseDetailModal from '../components/ReleaseDetailModal.vue'
import MarkdownContent from '../components/common/MarkdownContent.vue'
import { useSettingsStore } from '../stores/settings'
import { useCatalogStore } from '../stores/catalog'
import { useAgentStore } from '../stores/agent'
import { openReleaseUrl, copyImageToClipboard, copyTextToClipboard } from '../api/client'
import { translateRelease, setNotificationState } from '../api/releases'
import { events } from '../bindings'
import type { ReleaseTranslateChunk } from '../bindings'
import type { ReleaseInfo } from '../api/releases'
import { dispatchFind } from '../composables/contextMenuBus'
import { t } from '../i18n'

vi.mock('../api/client', () => ({
  openReleaseUrl: vi.fn(),
  copyImageToClipboard: vi.fn(),
  copyTextToClipboard: vi.fn(),
}))

vi.mock('../api/releases', () => ({
  translateRelease: vi.fn(),
  setReleaseFlag: vi.fn(),
  setNotificationState: vi.fn(),
}))

// 分片由后端经事件推进：测试持住监听回调自行投递（真 Tauri 环境外无处可发）
vi.mock('../bindings', () => ({
  events: {
    releaseTranslateChunk: { listen: vi.fn() },
  },
}))
const { mockPopupContextMenu } = vi.hoisted(() => ({
  mockPopupContextMenu: vi.fn().mockResolvedValue(true),
}))
vi.mock('../composables/useAppContextMenu', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../composables/useAppContextMenu')>()
  return { ...actual, popupContextMenu: mockPopupContextMenu }
})

import { activeAppMenu, type AppMenuItem } from '../composables/useAppContextMenu'
import { menuLabels, triggerMenuItem } from './helpers/contextMenuMock'

function lastContextMenuItems(): AppMenuItem[] {
  const call = mockPopupContextMenu.mock.calls.at(-1)
  return (call?.[0] ?? []) as AppMenuItem[]
}

const translateReleaseMock = vi.mocked(translateRelease)

const openReleaseUrlMock = vi.mocked(openReleaseUrl)
const copyImageMock = vi.mocked(copyImageToClipboard)
const copyTextMock = vi.mocked(copyTextToClipboard)

function makeRelease(body: string | null): ReleaseInfo {
  return {
    id: 1,
    source_id: 1,
    source_type: 'github',
    owner: 'o',
    repo: 'r',
    tag_name: 'v1.0.0',
    release_name: 'v1.0.0',
    html_url: 'https://github.com/o/r/releases/tag/v1.0.0',
    published_at: '2024-01-01T00:00:00Z',
    prerelease: false,
    body,
    detected_at: '2024-01-01T00:00:00Z',
    notification_status: 'clicked',
    ai_summary: null,
    body_translated: null,
    extra_metadata: null,
    source_description: null,
    flag: 0,
    version_bump: null,
  }
}

const BODY_WITH_LINK_AND_IMAGE =
  'see [release notes](https://example.com/notes) and ![shot](https://img.example.com/p.png) end'

function mountModal(body: string | null = BODY_WITH_LINK_AND_IMAGE) {
  return mount(ReleaseDetailModal, {
    attachTo: document.body,
    props: { release: makeRelease(body), position: 1, total: 1, hasPrev: false, hasNext: false },
  })
}

interface ModalStoreOverrides {
  aiEnabled?: boolean
  agentEnabled?: boolean
  openAgentWorkspace?: ReturnType<typeof vi.fn>
}

function mountModalWithRelease(release: ReleaseInfo, overrides: ModalStoreOverrides = {}) {
  const settingsStore = useSettingsStore()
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
  return mount(ReleaseDetailModal, {
    attachTo: document.body,
    props: { release, position: 1, total: 1, hasPrev: false, hasNext: false },
  })
}

// 详情弹窗与卡片共用同一套长文本策略（仓库名/版本号可省略 + title 兜底）
describe('ReleaseDetailModal — 长文本截断兜底', () => {
  it('仓库名与版本号都带 title（截断后可取回完整值）', async () => {
    const release = {
      ...makeRelease(null),
      owner: 'example-org',
      repo: 'example-repo',
      tag_name: 'dsh-v0.1.7-rc.2',
    }
    const wrapper = mountModalWithRelease(release)
    await nextTick()

    expect(document.body.querySelector('.release-detail-repo')?.getAttribute('title'))
      .toBe('example-org/example-repo')
    expect(document.body.querySelector('.release-detail-tag')?.getAttribute('title'))
      .toBe('dsh-v0.1.7-rc.2')
    wrapper.unmount()
  })

  it('RSS 源详情页显示博客名称而非带尾随斜杠的 Feed URL，且隐藏原始 guid tag', async () => {
    const release = {
      ...makeRelease('Article body'),
      source_type: 'rss',
      owner: 'https://example.com/feed.xml',
      repo: '',
      source_description: 'Example Tech Blog',
      tag_name: 'https://example.com/posts/1',
      release_name: 'Example Article',
    }
    const wrapper = mountModalWithRelease(release)
    await nextTick()

    const repoEl = document.body.querySelector('.release-detail-repo')
    expect(repoEl?.textContent).toBe('Example Tech Blog')
    expect(repoEl?.getAttribute('title')).toBe('Example Tech Blog')
    expect(document.body.querySelector('.release-detail-tag')).toBeNull()
    expect(document.body.querySelector('.release-detail-title')?.textContent).toBe('Example Article')
    wrapper.unmount()
  })
})

function contextmenu(target: Element) {
  target.dispatchEvent(
    new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 100, clientY: 200 }),
  )
}

beforeEach(() => {
  copyTextMock.mockResolvedValue(undefined)
})
afterEach(() => {
  document.body.innerHTML = ''
  vi.clearAllMocks()
})

describe('ReleaseDetailModal 正文右键菜单', () => {
  it('右键链接：显示「打开/复制链接」，复制链接写入剪贴板', async () => {
    const wrapper = mountModal()
    const anchor = document.body.querySelector('.release-detail-body a')!
    expect(anchor).toBeTruthy()

    contextmenu(anchor)
    await nextTick()

    expect(menuLabels(lastContextMenuItems())).toEqual(['打开', '复制链接'])

    await triggerMenuItem(lastContextMenuItems(), 'detail-copy-link')
    await nextTick()
    expect(copyTextMock).toHaveBeenCalledWith('https://example.com/notes')
    wrapper.unmount()
  })

  it('右键链接选择「打开」：调用系统浏览器而非应用内导航', async () => {
    const wrapper = mountModal()
    const anchor = document.body.querySelector('.release-detail-body a')!

    contextmenu(anchor)
    await nextTick()
    await triggerMenuItem(lastContextMenuItems(), 'detail-open-link')
    await nextTick()

    expect(openReleaseUrlMock).toHaveBeenCalledWith('https://example.com/notes')
    wrapper.unmount()
  })

  it('右键图片：显示「复制图片/复制图片链接/打开」，复制图片走下载+转码流程', async () => {
    const wrapper = mountModal()
    const img = document.body.querySelector('.release-detail-body img')!
    expect(img).toBeTruthy()

    contextmenu(img)
    await nextTick()

    expect(menuLabels(lastContextMenuItems())).toEqual(['复制图片', '复制图片链接', '打开'])

    copyImageMock.mockResolvedValue(undefined)
    await triggerMenuItem(lastContextMenuItems(), 'detail-copy-image')
    await nextTick()
    expect(copyImageMock).toHaveBeenCalledWith('https://img.example.com/p.png')
    wrapper.unmount()
  })

  it('右键图片「打开」：在浏览器打开图片地址', async () => {
    const wrapper = mountModal()
    const img = document.body.querySelector('.release-detail-body img')!

    contextmenu(img)
    await nextTick()
    await triggerMenuItem(lastContextMenuItems(), 'detail-open-image')
    await nextTick()

    expect(openReleaseUrlMock).toHaveBeenCalledWith('https://img.example.com/p.png')
    wrapper.unmount()
  })

  it('右键普通文本（无选区）：显示「复制内容」并复制整篇正文', async () => {
    const wrapper = mountModal()
    const body = document.body.querySelector('.release-detail-body')!

    contextmenu(body)
    await nextTick()

    expect(menuLabels(lastContextMenuItems())).toEqual(['复制内容'])

    await triggerMenuItem(lastContextMenuItems(), 'detail-copy-content')
    await nextTick()
    expect(copyTextMock).toHaveBeenCalledWith(BODY_WITH_LINK_AND_IMAGE)
    wrapper.unmount()
  })

  it('正文划词右键：显示「复制」与「发送选中文本到 Agent」，点击发送附带版本上下文且保持详情页打开', async () => {
    const openWs = vi.fn()
    const release = { ...makeRelease(BODY_WITH_LINK_AND_IMAGE), id: 42 }
    const wrapper = mountModalWithRelease(release, { agentEnabled: true, openAgentWorkspace: openWs })
    const selSpy = vi.spyOn(window, 'getSelection').mockReturnValue({ toString: () => 'Breaking change note' } as unknown as Selection)

    const body = document.body.querySelector('.release-detail-body')!
    contextmenu(body)
    await nextTick()

    expect(menuLabels(lastContextMenuItems())).toEqual([
      t('context.copy'),
      t('context.send_selection_to_agent'),
    ])

    await triggerMenuItem(lastContextMenuItems(), 'detail-send-selection-agent')
    await nextTick()

    expect(openWs).toHaveBeenCalledWith({
      entities: [{ kind: 'release', id: 42 }],
      text: 'Breaking change note',
    })
    expect(wrapper.emitted('close')).toBeUndefined()
    selSpy.mockRestore()
    wrapper.unmount()
  })
})

describe('ReleaseDetailModal 内容视图切换（摘要 / 译文 / 原文）', () => {
  function makeFullRelease(): ReleaseInfo {
    return { ...makeRelease('## 原文内容'), ai_summary: '这是摘要', body_translated: '## 译文内容' }
  }

  function mountFull(release: ReleaseInfo) {
    return mount(ReleaseDetailModal, {
      attachTo: document.body,
      props: { release, position: 1, total: 1, hasPrev: false, hasNext: false },
    })
  }

  function tabLabels(): string[] {
    return Array.from(document.body.querySelectorAll('.release-detail-tabs .release-view-tab'))
      .map(b => b.textContent?.trim() ?? '')
  }

  it('三种内容齐备时显示摘要/译文/原文标签，默认选中译文并渲染译文', () => {
    const wrapper = mountFull(makeFullRelease())

    expect(tabLabels()).toEqual(['摘要', '译文', '原文'])
    expect(document.body.querySelector('.release-view-tab.active')?.textContent?.trim()).toBe('译文')
    expect(document.body.querySelector('.release-detail-markdown')?.textContent).toContain('译文内容')
    wrapper.unmount()
  })

  it('点击摘要标签切换显示摘要内容', async () => {
    const wrapper = mountFull(makeFullRelease())

    const tabs = Array.from(document.body.querySelectorAll<HTMLButtonElement>('.release-detail-tabs .release-view-tab'))
    tabs[0].click()
    await nextTick()

    expect(document.body.querySelector('.release-view-tab.active')?.textContent?.trim()).toBe('摘要')
    expect(document.body.querySelector('.release-detail-markdown')?.textContent).toContain('这是摘要')
    wrapper.unmount()
  })

  it('无译文时默认选中原版', () => {
    const wrapper = mountFull({ ...makeRelease('## 原文内容'), ai_summary: '这是摘要' })

    expect(tabLabels()).toEqual(['摘要', '原文'])
    expect(document.body.querySelector('.release-view-tab.active')?.textContent?.trim()).toBe('原文')
    wrapper.unmount()
  })
})

describe('ReleaseDetailModal — 流式翻译', () => {
  type ChunkEvent = { payload: ReleaseTranslateChunk }
  let chunkHandler: ((e: ChunkEvent) => void) | null = null

  function emitChunk(releaseId: number, delta: string) {
    chunkHandler?.({ payload: { release_id: releaseId, delta } })
  }

  /** 等过合帧窗口（50ms，见 useReleaseTranslate 的 STREAM_FLUSH_MS）。 */
  function waitFrame() {
    return new Promise((r) => setTimeout(r, 60))
  }

  /** 可控完成时机的命令承诺：先投分片再放行，否则命令会在分片到达前就收场。 */
  function deferred() {
    let resolve!: () => void
    let reject!: (e: unknown) => void
    const promise = new Promise<void>((res, rej) => {
      resolve = res
      reject = rej
    })
    return { promise, resolve, reject }
  }

  function mountWithAi(release: ReleaseInfo) {
    return mountModalWithRelease(release, { aiEnabled: true })
  }

  function actionButton(label: string): HTMLButtonElement | undefined {
    return Array.from(document.body.querySelectorAll<HTMLButtonElement>('.release-detail-actions .btn-sm'))
      .find((b) => b.textContent?.trim() === label)
  }

  function bodyText(): string {
    return document.body.querySelector('.release-detail-markdown')?.textContent ?? ''
  }

  function interruptedNotice(): Element | null {
    return document.body.querySelector('.release-detail-interrupted')
  }

  beforeEach(() => {
    chunkHandler = null
    vi.mocked(events.releaseTranslateChunk.listen).mockImplementation((cb) => {
      chunkHandler = cb as unknown as (e: ChunkEvent) => void
      return Promise.resolve(vi.fn())
    })
  })

  it('分片边收边渲染，不再只显示「正在翻译」提示', async () => {
    const cmd = deferred()
    translateReleaseMock.mockImplementation(() => cmd.promise)
    const wrapper = mountWithAi(makeRelease('## 原文内容'))

    actionButton(t('context.translate'))!.click()
    await flushPromises()

    // 分片未到时仍是提示
    expect(document.body.querySelector('.release-detail-translating')?.textContent).toContain(t('release.translating_hint'))

    emitChunk(1, '## 译文')
    await waitFrame()

    expect(bodyText()).toContain('译文')
    expect(document.body.querySelector('.release-detail-translating')).toBeNull()

    // 流式缓冲不写 Markdown 渲染缓存（内容每帧都变，会冲掉静态场景的缓存条目）
    expect((wrapper.findComponent(MarkdownContent).props() as { noCache?: boolean }).noCache).toBe(true)
    // 还在出字：没有中断可言
    expect(interruptedNotice()).toBeNull()

    cmd.resolve()
    await flushPromises()
    wrapper.unmount()
  })

  it('流式缓冲在缓冲期渲染，落库后交回 props（不重复显示）', async () => {
    const cmd = deferred()
    translateReleaseMock.mockImplementation(() => cmd.promise)
    const release = reactive(makeRelease('## 原文内容'))
    const wrapper = mountWithAi(release)

    actionButton(t('context.translate'))!.click()
    await flushPromises()

    emitChunk(1, '半截译文')
    await waitFrame()
    expect(bodyText()).toContain('半截译文')

    cmd.resolve()
    await flushPromises()
    // 列表刷新前仍靠缓冲兜住（否则这里会闪一下空白）
    expect(bodyText()).toContain('半截译文')

    release.body_translated = '完整译文'
    await nextTick()

    expect(bodyText()).toContain('完整译文')
    expect(bodyText()).not.toContain('半截译文')
    expect((wrapper.findComponent(MarkdownContent).props() as { noCache?: boolean }).noCache).toBe(false)
    // 落库了就是完整译文，提示必须消失
    expect(interruptedNotice()).toBeNull()
    wrapper.unmount()
  })

  it('翻译失败但有分片：保留部分译文、停在译文视图，且仍可逆重试', async () => {
    const cmd = deferred()
    translateReleaseMock.mockImplementation(() => cmd.promise)
    const release = reactive(makeRelease('## 原文内容'))
    const wrapper = mountWithAi(release)

    actionButton(t('context.translate'))!.click()
    await flushPromises()
    emitChunk(1, '半截译文')
    await waitFrame()

    cmd.reject(new Error('boom'))
    await flushPromises()

    // 不回退到原文：部分译文是此刻唯一能看到的内容
    expect(bodyText()).toContain('半截译文')
    expect(bodyText()).not.toContain('原文内容')
    // 末尾红字中断提示：不完整必须说出来，否则会被当完整译文引用/复制
    expect(interruptedNotice()?.textContent).toContain(t('release.translate_interrupted'))
    // 标签不再是「翻译中...」（已收场）
    const activeTab = document.body.querySelector('.release-view-tab.active')?.textContent?.trim()
    expect(activeTab).toBe(t('release.view_translated'))

    // 重试入口留着：按钮消失等于逼用户先切回原文
    const retry = actionButton(t('context.translate'))
    expect(retry).toBeTruthy()
    expect(retry!.disabled).toBe(false)

    retry!.click()
    await flushPromises()
    expect(translateReleaseMock).toHaveBeenCalledTimes(2)
    wrapper.unmount()
  })

  it('翻译失败且无任何分片：回退原文（既有行为）', async () => {
    translateReleaseMock.mockRejectedValue(new Error('boom'))
    const wrapper = mountWithAi(makeRelease('## 原文内容'))

    actionButton(t('context.translate'))!.click()
    await flushPromises()

    expect(bodyText()).toContain('原文内容')
    expect(document.body.querySelector('.release-detail-translating')).toBeNull()
    // 失败后译文标签消失（无译文可看）
    const labels = Array.from(document.body.querySelectorAll('.release-view-tab')).map((b) => b.textContent?.trim())
    expect(labels).not.toContain(t('release.view_translated'))
    // 什么都没有生成：没有可标记为「不完整」的内容
    expect(interruptedNotice()).toBeNull()
    wrapper.unmount()
  })

  it('跟随到底部只在收字时生效：切版本清空缓冲不会把视图又拽回底部', async () => {
    const cmd = deferred()
    translateReleaseMock.mockImplementation(() => cmd.promise)
    const release = reactive(makeRelease('## 原文内容'))
    const wrapper = mountWithAi(release)

    actionButton(t('context.translate'))!.click()
    await flushPromises()

    // jsdom 无布局：尺寸与滚动全靠打的桩（scrollTop 900 即「贴底」）
    const body = document.body.querySelector('.release-detail-body') as HTMLElement
    const scrolled: number[] = []
    Object.defineProperty(body, 'scrollHeight', { value: 1000, configurable: true })
    Object.defineProperty(body, 'clientHeight', { value: 100, configurable: true })
    Object.defineProperty(body, 'scrollTop', {
      get: () => 900,
      set: (v: number) => { scrolled.push(v) },
      configurable: true,
    })
    Object.defineProperty(body, 'scrollTo', { value: () => {}, configurable: true })

    emitChunk(1, '半截译文')
    await waitFrame()
    await nextTick()
    expect(scrolled).toContain(1000)

    // 切版本：清空缓冲同样触发跟随的 watcher，但此刻显示的已不是这条缓冲
    scrolled.length = 0
    release.id = 8
    await nextTick()
    await nextTick()
    await flushPromises()
    expect(scrolled).toEqual([])

    wrapper.unmount()
  })
})

describe('ReleaseDetailModal — 弹窗内查找', () => {
  let activeWrapper: ReturnType<typeof mount> | null = null

  afterEach(() => {
    activeWrapper?.unmount()
    activeWrapper = null
  })

  function mountFindable(body: string, extraProps: Record<string, unknown> = {}) {
    activeWrapper = mount(ReleaseDetailModal, {
      attachTo: document.body,
      props: {
        release: makeRelease(body),
        position: 2,
        total: 3,
        hasPrev: true,
        hasNext: true,
        ...extraProps,
      },
    })
    return activeWrapper
  }

  function findInput(): HTMLInputElement | null {
    return document.body.querySelector('.release-detail-find-input')
  }

  function findCount(): string {
    return document.body.querySelector('.release-detail-find-count')?.textContent?.trim() ?? ''
  }

  function findNavButtons(): HTMLButtonElement[] {
    return Array.from(document.body.querySelectorAll<HTMLButtonElement>('.release-detail-find-btn'))
  }

  it('dispatchFind 打开查找栏，支持计数、Enter/Shift+Enter/F3 与按钮循环跳转', async () => {
    const wrapper = mountFindable('Fix alpha bug. Another Alpha issue. Final ALPHA patch.')
    await nextTick()

    expect(findInput()).toBeNull()
    expect(dispatchFind()).toBe(true)
    await nextTick()

    const input = findInput()!
    expect(input).not.toBeNull()
    input.value = 'alpha'
    input.dispatchEvent(new Event('input'))
    await nextTick()
    await nextTick()

    expect(findCount()).toBe('1 / 3')

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
    await nextTick()
    expect(findCount()).toBe('2 / 3')

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
    await nextTick()
    expect(findCount()).toBe('3 / 3')

    // 末尾再 Enter 回到第一项
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
    await nextTick()
    expect(findCount()).toBe('1 / 3')

    // Shift+Enter 反向绕回到末尾
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey: true, bubbles: true, cancelable: true }))
    await nextTick()
    expect(findCount()).toBe('3 / 3')

    // F3 / Shift+F3 在非输入框焦点下也可跳转
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'F3', bubbles: true, cancelable: true }))
    await nextTick()
    expect(findCount()).toBe('1 / 3')

    // 按钮导航（第 0 个上一个，第 1 个下一个）
    const [prevBtn, nextBtn] = findNavButtons()
    nextBtn.click()
    await nextTick()
    expect(findCount()).toBe('2 / 3')
    prevBtn.click()
    await nextTick()
    expect(findCount()).toBe('1 / 3')

    wrapper.unmount()
  })

  it('无匹配时显示 0 / 0 且上下导航按钮禁用', async () => {
    const wrapper = mountFindable('only ordinary text')
    dispatchFind()
    await nextTick()

    const input = findInput()!
    input.value = 'nonexistent'
    input.dispatchEvent(new Event('input'))
    await nextTick()
    await nextTick()

    expect(findCount()).toBe('0 / 0')
    expect(document.body.querySelector('.release-detail-find-count')?.classList.contains('no-match')).toBe(true)
    const [prevBtn, nextBtn] = findNavButtons()
    expect(prevBtn.disabled).toBe(true)
    expect(nextBtn.disabled).toBe(true)

    wrapper.unmount()
  })

  it('查找框聚焦时按 ←/→ 不触发版本切换，失焦后恢复版本切换', async () => {
    const wrapper = mountFindable('alpha beta')
    dispatchFind()
    await nextTick()

    const input = findInput()!
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true, cancelable: true }))
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    await nextTick()
    expect(wrapper.emitted('navigate')).toBeUndefined()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    await nextTick()
    expect(wrapper.emitted('navigate')).toEqual([[1]])

    wrapper.unmount()
  })

  it('Esc 先关闭查找栏不关弹窗，再次 Esc 才关闭弹窗；IME 组合期不触发', async () => {
    const wrapper = mountFindable('alpha beta')
    dispatchFind()
    await nextTick()

    const input = findInput()!
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', isComposing: true, bubbles: true, cancelable: true }))
    await nextTick()
    expect(findInput()).not.toBeNull()

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await nextTick()
    expect(findInput()).toBeNull()
    expect(wrapper.emitted('close')).toBeUndefined()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await nextTick()
    expect(wrapper.emitted('close')).toHaveLength(1)

    wrapper.unmount()
  })

  it('首次打开查找栏时预填列表 searchQuery', async () => {
    const wrapper = mountFindable('memory leak fix and memory optimization', { searchQuery: 'memory' })
    dispatchFind()
    await nextTick()
    await nextTick()

    expect(findInput()?.value).toBe('memory')
    expect(findCount()).toBe('1 / 2')

    wrapper.unmount()
  })

  it('图片灯箱打开时 dispatchFind 仍消费事件但不打开查找栏，且灯箱 Esc 不误关弹窗', async () => {
    const wrapper = mountFindable('![shot](https://img.example.com/p.png) alpha')
    await nextTick()

    const img = document.body.querySelector<HTMLImageElement>('.release-detail-body img')!
    img.click()
    await nextTick()
    expect(document.body.querySelector('.lightbox-stage')).not.toBeNull()

    expect(dispatchFind()).toBe(true)
    await nextTick()
    expect(findInput()).toBeNull()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await nextTick()
    expect(wrapper.emitted('close')).toBeUndefined()

    wrapper.unmount()
  })

  it('弹窗卸载后注销查找处理器，dispatchFind 不再消费', () => {
    const wrapper = mountFindable('alpha')
    expect(dispatchFind()).toBe(true)
    wrapper.unmount()
    expect(dispatchFind()).toBe(false)
  })
})

// ── 状态操作组：弹窗内闭环 ──────────────────────────────

describe('ReleaseDetailModal — 状态操作组', () => {
  const setNotificationStateMock = vi.mocked(setNotificationState)

  beforeEach(() => {
    setNotificationStateMock.mockReset().mockResolvedValue(undefined)
  })

  function actionButton(label: string): HTMLButtonElement | undefined {
    return Array.from(document.body.querySelectorAll<HTMLButtonElement>('.release-detail-actions .btn-sm'))
      .find(b => b.textContent?.trim() === label)
  }

  function actionLabels(): string[] {
    return Array.from(document.body.querySelectorAll<HTMLButtonElement>('.release-detail-actions .btn-sm'))
      .map(b => b.textContent?.trim() ?? '')
  }

  function unreadRelease(): ReleaseInfo {
    return { ...makeRelease('## 正文'), notification_status: 'pending' }
  }

  it('未读条目：提供「标记已读」与「忽略」', () => {
    const wrapper = mountModalWithRelease(unreadRelease())

    expect(actionLabels()).toContain(t('release.mark_read'))
    expect(actionLabels()).toContain(t('release.ignore'))
    wrapper.unmount()
  })

  it('已读条目：不再显示状态操作按钮与孤分隔线', () => {
    const wrapper = mountModalWithRelease({ ...makeRelease('## 正文'), notification_status: 'clicked' })

    expect(actionLabels()).not.toContain(t('release.mark_read'))
    expect(actionLabels()).not.toContain(t('release.ignore'))
    expect(document.body.querySelector('.release-detail-actions-divider')).toBeNull()
    wrapper.unmount()
  })

  it('已忽略条目：不再显示「标记已读」与孤分隔线', () => {
    const wrapper = mountModalWithRelease({ ...makeRelease('## 正文'), notification_status: 'ignored' })

    expect(actionLabels()).not.toContain(t('release.mark_read'))
    expect(document.body.querySelector('.release-detail-actions-divider')).toBeNull()
    wrapper.unmount()
  })

  it('未知历史状态：不渲染状态组，分隔线也不留孤竖线', () => {
    const wrapper = mountModalWithRelease({ ...makeRelease('## 正文'), notification_status: 'unread' as never })

    expect(actionLabels()).not.toContain(t('release.mark_read'))
    expect(document.body.querySelector('.release-detail-actions-divider')).toBeNull()
    wrapper.unmount()
  })

  it('点击「标记已读」→ setNotificationState(id, clicked) 并请求刷新', async () => {
    const wrapper = mountModalWithRelease(unreadRelease())

    actionButton(t('release.mark_read'))!.click()
    await flushPromises()

    expect(setNotificationStateMock.mock.calls[0].slice(0, 2)).toEqual([1, 'clicked'])
    expect(wrapper.emitted('update')).toHaveLength(1)
    wrapper.unmount()
  })

  it('点击「忽略」→ setNotificationState(id, ignored)', async () => {
    const wrapper = mountModalWithRelease(unreadRelease())

    actionButton(t('release.ignore'))!.click()
    await flushPromises()

    expect(setNotificationStateMock.mock.calls[0].slice(0, 2)).toEqual([1, 'ignored'])
    wrapper.unmount()
  })

  it('状态更新失败：给出提示且不刷新列表', async () => {
    setNotificationStateMock.mockRejectedValueOnce(new Error('boom'))
    const wrapper = mountModalWithRelease(unreadRelease())

    actionButton(t('release.mark_read'))!.click()
    await flushPromises()

    expect(wrapper.emitted('update')).toBeFalsy()
    wrapper.unmount()
  })

  // 删除已从底栏移除（低频破坏性操作留在卡片右键菜单），底栏不得再出现它
  it('底栏不再提供「删除」（留给卡片右键菜单）', () => {
    const wrapper = mountModalWithRelease(unreadRelease())

    expect(actionLabels()).not.toContain(t('context.delete_release'))
    wrapper.unmount()
  })

  it('翻页按钮图标化：无可视文字，靠 title/aria-label 表达语义', async () => {
    const wrapper = mount(ReleaseDetailModal, {
      attachTo: document.body,
      props: { release: unreadRelease(), position: 2, total: 5, hasPrev: true, hasNext: true },
    })
    await nextTick()

    const navButtons = Array.from(document.body.querySelectorAll<HTMLButtonElement>('.release-detail-nav .release-detail-icon-btn'))
    expect(navButtons).toHaveLength(2)
    for (const btn of navButtons) {
      expect(btn.textContent?.trim()).toBe('')
      expect(btn.querySelector('svg')).not.toBeNull()
    }
    expect(navButtons[0].getAttribute('title')).toBe(t('release.prev_release'))
    expect(navButtons[0].getAttribute('aria-label')).toBe(t('release.prev_release'))
    expect(navButtons[1].getAttribute('aria-label')).toBe(t('release.next_release'))
    // 位置指示保留文字（图标化只作用于翻页动作）
    expect(document.body.querySelector('.release-detail-position')?.textContent?.trim()).toBe('2 / 5')

    navButtons[0].click()
    navButtons[1].click()
    await nextTick()
    expect(wrapper.emitted('navigate')).toEqual([[-1], [1]])
    wrapper.unmount()
  })

  it('上下文菜单打开时，ArrowLeft / ArrowRight 不穿透触发弹窗翻页', async () => {
    const wrapper = mount(ReleaseDetailModal, {
      attachTo: document.body,
      props: { release: unreadRelease(), position: 2, total: 5, hasPrev: true, hasNext: true },
    })
    await nextTick()

    activeAppMenu.value = {
      id: 1,
      items: [{ id: 'a', text: 'A', action: () => {} }],
      position: { x: 10, y: 10 },
      returnFocusEl: null,
      toggleEl: null,
    }
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    expect(wrapper.emitted('navigate')).toBeFalsy()

    activeAppMenu.value = null
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    expect(wrapper.emitted('navigate')).toEqual([[1]])
    wrapper.unmount()
  })

  it('Agent 未启用时无「发送到 Agent」入口', () => {
    const wrapper = mountModalWithRelease(unreadRelease())
    expect(actionLabels()).not.toContain(t('agent.send_to'))
    wrapper.unmount()
  })

  it('Agent 启用时点击「发送到 Agent」唤起工作区并保持二级详情页打开', async () => {
    const openAgentWorkspace = vi.fn()
    const wrapper = mountModalWithRelease(unreadRelease(), {
      agentEnabled: true,
      openAgentWorkspace,
    })

    actionButton(t('agent.send_to'))!.click()
    await flushPromises()

    expect(openAgentWorkspace).toHaveBeenCalledWith({ entities: [{ kind: 'release', id: 1 }] })
    expect(wrapper.emitted('close')).toBeUndefined()
    wrapper.unmount()
  })

  it('独立窗口模式隐藏返回/翻页/弹出按钮与 Agent 入口', async () => {
    const wrapper = mount(ReleaseDetailModal, {
      attachTo: document.body,
      props: {
        release: unreadRelease(),
        position: 1,
        total: 3,
        hasPrev: false,
        hasNext: true,
        standalone: true,
      },
    })
    await nextTick()

    expect(document.body.querySelector('.release-detail-back')).toBeNull()
    expect(document.body.querySelector('.release-detail-popout')).toBeNull()
    expect(document.body.querySelector('.release-detail-nav')).toBeNull()
    expect(actionLabels()).not.toContain(t('agent.send_to'))
    wrapper.unmount()
  })

  it('焦点位于 Agent 工作区或上层模态框时，Escape 与方向键不关闭/翻页二级详情页', async () => {
    const wrapper = mount(ReleaseDetailModal, {
      attachTo: document.body,
      props: { release: unreadRelease(), position: 2, total: 5, hasPrev: true, hasNext: true },
    })
    await nextTick()

    const agentPane = document.createElement('div')
    agentPane.className = 'agent-ws'
    const agentBtn = document.createElement('button')
    agentPane.appendChild(agentBtn)
    document.body.appendChild(agentPane)
    agentBtn.focus()

    agentBtn.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    agentBtn.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }))
    agentBtn.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    await nextTick()

    expect(wrapper.emitted('close')).toBeUndefined()
    expect(wrapper.emitted('navigate')).toBeUndefined()

    agentPane.remove()
    wrapper.unmount()
  })

  it('固定顶栏承载返回与视图切换，发布时间与标题随正文滚动且不计入页内查找命中', async () => {
    const release = {
      ...makeRelease('alpha in body'),
      release_name: 'alpha in title',
      ai_summary: 'summary text',
    }
    const wrapper = mountModalWithRelease(release)
    await nextTick()

    const top = document.body.querySelector('.release-detail-top')!
    const body = document.body.querySelector('.release-detail-body')!
    const backBtn = top.querySelector('.release-detail-back')
    expect(backBtn).not.toBeNull()
    expect(backBtn?.getAttribute('title')).toContain('Esc')
    expect(top.querySelector('.release-detail-tabs')).not.toBeNull()
    expect(body.querySelector('.release-detail-meta')).not.toBeNull()
    expect(body.querySelector('.release-detail-title')?.textContent).toBe('alpha in title')

    expect(dispatchFind()).toBe(true)
    await nextTick()
    expect(top.querySelector('.release-detail-find')).not.toBeNull()

    const input = document.body.querySelector<HTMLInputElement>('.release-detail-find-input')!
    input.value = 'alpha'
    input.dispatchEvent(new Event('input'))
    await nextTick()
    await nextTick()
    expect(document.body.querySelector('.release-detail-find-count')?.textContent?.trim()).toBe('1 / 1')

    wrapper.unmount()
  })

  it('划选被跳过的标题文本按 Ctrl+F 不会预填导致无匹配', async () => {
    const release = {
      ...makeRelease('only body text'),
      release_name: 'unique title phrase',
    }
    const wrapper = mountModalWithRelease(release)
    await nextTick()

    const titleTextNode = document.body.querySelector('.release-detail-title')!.firstChild!
    const selSpy = vi.spyOn(window, 'getSelection').mockReturnValue({
      rangeCount: 1,
      isCollapsed: false,
      anchorNode: titleTextNode,
      toString: () => 'unique title phrase',
    } as unknown as Selection)

    expect(dispatchFind()).toBe(true)
    await nextTick()
    expect(document.body.querySelector<HTMLInputElement>('.release-detail-find-input')?.value).toBe('')

    selSpy.mockRestore()
    wrapper.unmount()
  })

  it('Alt+ArrowLeft 与鼠标后退侧键关闭内嵌详情，菜单/全局遮罩/跨区/独立窗口不穿透', async () => {
    function dispatchBackClick(downTarget: EventTarget = document.body, upTarget: EventTarget = downTarget) {
      const pDown = new MouseEvent('pointerdown', { button: 3, bubbles: true, cancelable: true })
      const mDown = new MouseEvent('mousedown', { button: 3, bubbles: true, cancelable: true })
      const mUp = new MouseEvent('mouseup', { button: 3, bubbles: true, cancelable: true })
      downTarget.dispatchEvent(pDown)
      downTarget.dispatchEvent(mDown)
      upTarget.dispatchEvent(mUp)
      return { pDown, mDown, mUp }
    }

    const wrapper = mount(ReleaseDetailModal, {
      attachTo: document.body,
      props: { release: unreadRelease(), position: 2, total: 5, hasPrev: true, hasNext: true },
    })
    await nextTick()

    // 输入框内按 Alt+ArrowLeft 不触发返回
    const input = document.createElement('input')
    document.body.appendChild(input)
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', altKey: true, bubbles: true, cancelable: true }))
    expect(wrapper.emitted('close')).toBeUndefined()
    input.remove()

    // 普通焦点下 Alt+ArrowLeft 返回列表（不触发上一版本翻页）
    const keyEv = new KeyboardEvent('keydown', { key: 'ArrowLeft', altKey: true, bubbles: true, cancelable: true })
    window.dispatchEvent(keyEv)
    expect(keyEv.defaultPrevented).toBe(true)
    expect(wrapper.emitted('close')).toHaveLength(1)
    expect(wrapper.emitted('navigate')).toBeUndefined()

    // 鼠标后退侧键（pointerdown → mousedown → mouseup）返回列表
    const { pDown, mDown, mUp } = dispatchBackClick()
    expect(pDown.defaultPrevented).toBe(true)
    expect(mDown.defaultPrevented).toBe(true)
    expect(mUp.defaultPrevented).toBe(true)
    expect(wrapper.emitted('close')).toHaveLength(2)

    // 模拟 AppContextMenu 在 document capture 阶段的 pointerdown 同步置空 activeAppMenu：
    // window capture 先观察到菜单仍开着，随后的 mouseup 不得连带关闭详情页
    const closeMenuOnDocPointerDown = () => { activeAppMenu.value = null }
    document.addEventListener('pointerdown', closeMenuOnDocPointerDown, true)
    activeAppMenu.value = {
      id: 1,
      items: [{ id: 'a', text: 'A', action: () => {} }],
      position: { x: 10, y: 10 },
      returnFocusEl: null,
      toggleEl: null,
    }
    dispatchBackClick()
    document.removeEventListener('pointerdown', closeMenuOnDocPointerDown, true)
    expect(activeAppMenu.value).toBeNull()
    expect(wrapper.emitted('close')).toHaveLength(2)

    // 跨区按下/松开：在 Agent 面板按下侧键、拖到主区松开不得误关
    const agentPane = document.createElement('div')
    agentPane.className = 'agent-ws'
    document.body.appendChild(agentPane)
    dispatchBackClick(agentPane, document.body)
    expect(wrapper.emitted('close')).toHaveLength(2)
    agentPane.remove()

    // 全局模态遮罩（BaseModal 遮罩空白处 / StatsDevPanel）：侧键、Alt+ArrowLeft、Esc 均不穿透
    const modalOverlay = document.createElement('div')
    modalOverlay.className = 'base-modal-overlay'
    document.body.appendChild(modalOverlay)
    dispatchBackClick(modalOverlay)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', altKey: true, bubbles: true, cancelable: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    expect(wrapper.emitted('close')).toHaveLength(2)
    modalOverlay.remove()

    wrapper.unmount()

    // 独立窗口模式不响应 Alt+ArrowLeft 与鼠标后退侧键
    const standaloneWrapper = mount(ReleaseDetailModal, {
      attachTo: document.body,
      props: { release: unreadRelease(), position: 1, total: 1, hasPrev: false, hasNext: false, standalone: true },
    })
    await nextTick()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', altKey: true, bubbles: true, cancelable: true }))
    dispatchBackClick()
    expect(standaloneWrapper.emitted('close')).toBeUndefined()
    standaloneWrapper.unmount()
  })
})
