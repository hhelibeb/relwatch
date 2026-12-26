import { describe, it, expect, vi, afterEach } from 'vitest'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { resolve, join } from 'node:path'
import { mount, flushPromises } from '@vue/test-utils'
import StatsDevPanel from '../dev/StatsDevPanel.vue'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ confirm: vi.fn() }))

const MOCK_ROWS = [
  {
    key: 'source.add',
    total_count: 12,
    last_day: '2026-02-01',
    daily: [{ day: '2026-02-01', count: 12 }],
  },
  {
    key: 'release.translate',
    total_count: 5,
    last_day: '2026-02-02',
    daily: [
      { day: '2026-02-01', count: 2 },
      { day: '2026-02-02', count: 3 },
    ],
  },
]

afterEach(() => {
  vi.clearAllMocks()
})

/** 通用 mock：get_usage_stats 按调用次数依次返回 provider 提供的结果。 */
async function mockInvoke(getResults: unknown[][]) {
  const { invoke } = await import('@tauri-apps/api/core')
  let getCalls = 0
  ;(invoke as ReturnType<typeof vi.fn>).mockImplementation((cmd: string) => {
    if (cmd === 'get_usage_stats') {
      const idx = Math.min(getCalls, getResults.length - 1)
      getCalls++
      return Promise.resolve(getResults[idx])
    }
    return Promise.resolve(undefined)
  })
  return { invoke }
}

describe('StatsDevPanel', () => {
  it('渲染排行榜：事件名 + 次数 + 最近点击', async () => {
    await mockInvoke([MOCK_ROWS])
    const wrapper = mount(StatsDevPanel)
    await flushPromises()

    expect(wrapper.text()).toContain('功能使用统计')
    expect(wrapper.text()).toContain('添加源')
    expect(wrapper.text()).toContain('12')
    expect(wrapper.text()).toContain('AI 翻译')
    expect(wrapper.text()).toContain('5')
    expect(wrapper.text()).toContain('17') // 总点击
  })

  it('无映射的事件 key 兜底显示原始 key', async () => {
    await mockInvoke([[{ key: 'custom.future_event', total_count: 1, last_day: '2026-02-01', daily: [] }]])
    const wrapper = mount(StatsDevPanel)
    await flushPromises()
    expect(wrapper.text()).toContain('custom.future_event')
  })

  it('空数据显示空状态', async () => {
    await mockInvoke([[]])
    const wrapper = mount(StatsDevPanel)
    await flushPromises()
    expect(wrapper.text()).toContain('暂无统计数据')
  })

  it('清空按钮二次确认后调用 clear_usage_stats 并刷新', async () => {
    await mockInvoke([MOCK_ROWS, []])
    const { confirm } = await import('@tauri-apps/plugin-dialog')
    ;(confirm as ReturnType<typeof vi.fn>).mockResolvedValue(true)
    const { invoke } = await import('@tauri-apps/api/core')

    const wrapper = mount(StatsDevPanel)
    await flushPromises()
    expect(wrapper.text()).toContain('添加源')

    await wrapper.get('.btn-danger').trigger('click')
    await flushPromises()

    expect(confirm).toHaveBeenCalled()
    expect(invoke).toHaveBeenCalledWith('clear_usage_stats')
    expect(wrapper.text()).toContain('暂无统计数据')
  })

  it('点击遮罩触发 close 事件', async () => {
    await mockInvoke([MOCK_ROWS])
    const wrapper = mount(StatsDevPanel)
    await flushPromises()
    await wrapper.get('.stats-dev-overlay').trigger('click')
    expect(wrapper.emitted('close')).toBeTruthy()
  })

  it('汇总与被动指标独立展示，不扭曲主功能总点击，且支持按域筛选', async () => {
    await mockInvoke([[
      ...MOCK_ROWS,
      { key: 'local_api.caller.internal', total_count: 100, last_day: '2026-02-02', daily: [{ day: '2026-02-02', count: 100 }] },
      { key: 'release.auto_mark_read', total_count: 50, last_day: '2026-02-02', daily: [{ day: '2026-02-02', count: 50 }] },
    ]])
    const wrapper = mount(StatsDevPanel)
    await flushPromises()

    // 主功能总点击仅含 source.add (12) + release.translate (5) = 17
    expect(wrapper.get('.stats-dev-summary').text()).toContain('17')
    expect(wrapper.get('.stats-dev-aux').text()).toContain('控制面-内置 Agent 反查')
    expect(wrapper.get('.stats-dev-aux').text()).toContain('100')
    expect(wrapper.get('.stats-dev-aux').text()).toContain('详情自动已读')

    // 切到“监控源”分组后，只显示 source.add，隐藏 release.translate
    const sourceFilter = wrapper.findAll('.stats-dev-filter-btn').find(b => b.text() === '监控源')!
    await sourceFilter.trigger('click')
    expect(wrapper.get('.stats-dev-table').text()).toContain('添加源')
    expect(wrapper.get('.stats-dev-table').text()).not.toContain('AI 翻译')
  })

  it('EVENT_LABELS 双向覆盖前后端全部统计事件 key（无漏标、无僵尸项）', () => {
    const root = resolve(process.cwd())
    const panelSrc = readFileSync(resolve(root, 'src/dev/StatsDevPanel.vue'), 'utf-8')
    const labelBlock = panelSrc.match(/const EVENT_LABELS[\s\S]*?=\s*\{([\s\S]*?)\r?\n\}/)?.[1] ?? ''
    const labels = new Set([...labelBlock.matchAll(/'([^']+)'\s*:/g)].map(m => m[1]))

    const usageSrc = readFileSync(resolve(root, 'src/composables/useUsageTracking.ts'), 'utf-8')
    const legacyBlock = usageSrc.match(/export type LegacyUsageEventKey\s*=([\s\S]*?)(?:\r?\n\r?\n|\r?\nexport\b)/)?.[1] ?? ''
    const legacyKeys = new Set([...legacyBlock.matchAll(/'([^']+)'/g)].map(m => m[1]))

    const discovered = new Set<string>()
    function walkDir(dir: string, exts: string[], onFile: (file: string, text: string) => void) {
      for (const entry of readdirSync(dir)) {
        const full = join(dir, entry)
        if (statSync(full).isDirectory()) {
          if (entry === '__tests__' || entry === 'target') continue
          walkDir(full, exts, onFile)
        } else if (exts.some(ext => entry.endsWith(ext))) {
          onFile(entry, readFileSync(full, 'utf-8'))
        }
      }
    }

    // 1. 扫描全部前端源码（含嵌套三元表达式、模板字面量、prop/options 传递）
    walkDir(resolve(root, 'src'), ['.ts', '.vue'], (entry, text) => {
      if (entry === 'useUsageTracking.ts' || entry === 'StatsDevPanel.vue') return
      for (const m of text.matchAll(/\btrack\(([^)\n]+)\)/g)) {
        const arg = m[1]
        for (const lit of arg.matchAll(/'([a-z][a-z0-9_]*\.[a-z0-9_.]+)'/g)) {
          discovered.add(lit[1])
        }
      }
      for (const m of text.matchAll(/(?:trackOpenKey|trackKey|copyCodeTrackKey):\s*'([a-z][a-z0-9_]*\.[a-z0-9_.]+)'/g)) {
        discovered.add(m[1])
      }
      for (const m of text.matchAll(/copy-code-track-key="([a-z][a-z0-9_]*\.[a-z0-9_.]+)"/g)) {
        discovered.add(m[1])
      }
      // 展开显式动态模板字面量（nav.tab_${tab} / release.view_${value} / confirmAndMarkRead 传参）
      if (text.includes('track(`nav.tab_${tab}`)')) {
        for (const tab of ['sources', 'releases', 'logs', 'automation', 'settings']) {
          discovered.add(`nav.tab_${tab}`)
        }
      }
      if (text.includes('track(`release.view_${value}`)')) {
        for (const mode of ['simple', 'aggregated', 'calendar']) {
          discovered.add(`release.view_${mode}`)
        }
      }
      for (const m of text.matchAll(/await\s+confirmAndMarkRead\(/g)) {
        const start = (m.index ?? 0) + m[0].length
        let depth = 1
        let end = start
        while (end < text.length && depth > 0) {
          if (text[end] === '(') depth++
          else if (text[end] === ')') depth--
          end++
        }
        const callArgs = text.slice(start, end - 1)
        const lastKey = [...callArgs.matchAll(/'(release\.[a-z_]+)'/g)].at(-1)?.[1]
        if (lastKey) discovered.add(lastKey)
      }
    })

    // 2. 扫描整个 src-tauri/src 目录的后端统计上报点（含新增 Rust 文件）
    walkDir(resolve(root, 'src-tauri/src'), ['.rs'], (entry, text) => {
      if (entry === 'usage.rs') return
      // 去掉 #[cfg(test)] 模块，避免把单测示例 key 混入
      const prodCode = text.split(/#\[cfg\(test\)\]/)[0]
      for (const m of prodCode.matchAll(/(?:record_tray_usage|record_event_buffered|record_event_if_enabled)\([^,]+,\s*"([a-z][a-z0-9_]*\.[a-z0-9_.]+)"\)/g)) {
        discovered.add(m[1])
      }
      if (entry === 'notify.rs') {
        const actionBlock = prodCode.match(/match action\s*\{([\s\S]*?)\r?\n\s*\};/)?.[1] ?? ''
        for (const m of actionBlock.matchAll(/"(notify\.[a-z_]+)"/g)) discovered.add(m[1])
      }
      if (entry === 'handlers.rs') {
        for (const m of prodCode.matchAll(/"(local_api\.caller\.[a-z_]+)"/g)) discovered.add(m[1])
        const dispatchMatch = prodCode.match(/match method\.as_str\(\)\s*\{([\s\S]*?)_\s*=>/)
        for (const m of (dispatchMatch?.[1] ?? '').matchAll(/^\s*"([a-z_.]+)"\s*=>/gm)) {
          discovered.add(`local_api.${m[1]}`)
        }
      }
    })

    const missing = [...discovered].filter(k => !labels.has(k)).sort()
    const zombies = [...labels].filter(k => !discovered.has(k) && !legacyKeys.has(k)).sort()
    expect(missing).toEqual([])
    expect(zombies).toEqual([])
  })
})
