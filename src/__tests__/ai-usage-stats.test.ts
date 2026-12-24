import { describe, it, expect, vi, beforeEach } from 'vitest'
import { effectScope } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import {
  useAiUsageStats,
  buildHeatmap,
  heatLevel,
  heatmapWeeks,
  aggregateDonutBySource,
  aggregateDonutByAction,
  buildSourceTsv,
  resolveSourceLabels,
  formatTokens,
  dailyTotalTokens,
  todayUsage,
} from '../composables/useAiUsageStats'
import type { AiUsageSourceRow, AiUsageActionRow, AiUsageStats } from '../api/aiUsage'
import type { Source } from '../api/sources'
import { useCatalogStore } from '../stores/catalog'
import AiUsageHeatmap from '../components/AiUsageHeatmap.vue'
import { toDateKey } from '../utils/dateKey'

const { getAiUsageStatsMock, listSourcesMock } = vi.hoisted(() => ({
  getAiUsageStatsMock: vi.fn(),
  listSourcesMock: vi.fn(),
}))

vi.mock('../api/aiUsage', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/aiUsage')>()
  return { ...actual, getAiUsageStats: getAiUsageStatsMock }
})

vi.mock('../api/sources', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/sources')>()
  return { ...actual, listSources: listSourcesMock }
})

// AI Token 用量统计：热力图网格构建（GitHub 风格周列×7 行）、
// 饼图聚合（前 7 + 其他）、TSV 导出与 token 缩写。组件层只测
// AiUsageHeatmap 的格子渲染（色阶 class / future 占位 / 图例）。

describe('heatLevel', () => {
  it('0 与负值均为 0 档', () => {
    expect(heatLevel(0, 100)).toBe(0)
    expect(heatLevel(-5, 100)).toBe(0)
    expect(heatLevel(50, 0)).toBe(0) // maxTokens=0（空窗口）时全部 0 档
  })

  it('按相对最大值的四分位分档', () => {
    expect(heatLevel(25, 100)).toBe(1)
    expect(heatLevel(26, 100)).toBe(2)
    expect(heatLevel(50, 100)).toBe(2)
    expect(heatLevel(51, 100)).toBe(3)
    expect(heatLevel(75, 100)).toBe(3)
    expect(heatLevel(76, 100)).toBe(4)
    expect(heatLevel(100, 100)).toBe(4)
  })
})

describe('buildHeatmap', () => {
  const today = new Date(2026, 8, 15) // 2026-09-15（周二），本地时区

  it('末列包含今天所在周，列数 = maxWeeks', () => {
    const { weeks } = buildHeatmap([], today, 53)
    expect(weeks).toHaveLength(53)
    const lastWeek = weeks[52]
    // 列首为周日：2026-09-13 是周日
    expect(lastWeek[0].day).toBe('2026-09-13')
    // 周二（today）在列内第 3 行
    expect(lastWeek[2].day).toBe('2026-09-15')
  })

  it('晚于今天的日期是 future 占位、无数据', () => {
    const { weeks } = buildHeatmap([], today, 5)
    const lastWeek = weeks[4]
    expect(lastWeek[2].isFuture).toBe(false) // 今天不是 future
    expect(lastWeek[3].isFuture).toBe(true) // 9-16 晚于今天
    expect(lastWeek[6].isFuture).toBe(true)
  })

  it('有数据的日期计入 tokens/calls 并参与 maxTokens 分档', () => {
    const daily = [
      { day: '2026-09-14', prompt_tokens: 700, completion_tokens: 300, calls: 2 }, // 周一,1000
      { day: '2026-09-13', prompt_tokens: 100, completion_tokens: 50, calls: 1 }, // 周日,150
    ]
    const { weeks, maxTokens } = buildHeatmap(daily, today, 5)
    expect(maxTokens).toBe(1000)
    const lastWeek = weeks[4]
    expect(lastWeek[0].tokens).toBe(150)
    expect(lastWeek[0].calls).toBe(1)
    expect(lastWeek[0].level).toBe(1) // 150/1000 ≤ 0.25 → 1 档
    expect(lastWeek[1].tokens).toBe(1000)
    expect(lastWeek[1].level).toBe(4)
    expect(lastWeek[2].tokens).toBe(0)
    expect(lastWeek[2].level).toBe(0)
  })

  it('窗口外的数据不出现（maxWeeks 收窄）', () => {
    const daily = [{ day: '2026-07-01', prompt_tokens: 1, completion_tokens: 0, calls: 1 }]
    const { weeks } = buildHeatmap(daily, today, 4)
    const allCells = weeks.flat()
    expect(allCells.find((c) => c.day === '2026-07-01')).toBeUndefined()
  })
})

describe('AiUsageHeatmap 组件', () => {
  // tooltip 通过 Teleport 挂到 body（宿主弹窗的 transform 会被当成 fixed 包含块并裁切），
  // 故断言要查 document.body 而非 wrapper
  const tooltipEl = () => document.body.querySelector('.heatmap-tooltip')

  it('渲染 maxWeeks×7 个格子 + 图例，future 格不触发 tooltip', async () => {
    const data = buildHeatmap(
      [{ day: '2026-09-14', prompt_tokens: 500, completion_tokens: 500, calls: 3 }],
      new Date(2026, 8, 15),
      5,
    )
    const wrapper = mount(AiUsageHeatmap, { props: { data } })
    const cells = wrapper.findAll('.heatmap-grid .heatmap-cell')
    expect(cells).toHaveLength(5 * 7)
    // 有数据的日子 500/500 → 4 档
    const hot = cells.find((c) => c.classes().includes('heat-4'))
    expect(hot).toBeDefined()
    expect(wrapper.findAll('.heatmap-legend .heatmap-cell')).toHaveLength(5) // 图例 5 级
    // future 占位格即使触发 mouseenter（真实浏览器中被 CSS visibility:hidden 挡住）也不显示 tooltip
    const future = cells.find((c) => c.classes().includes('heat-future'))!
    expect(future).toBeDefined()
    await future.trigger('mouseenter')
    expect(tooltipEl()).toBeNull()
    wrapper.unmount()
  })

  it('有数据的格子 hover 显示 tooltip，离开后清除', async () => {
    const data = buildHeatmap(
      [{ day: '2026-09-14', prompt_tokens: 500, completion_tokens: 500, calls: 3 }],
      new Date(2026, 8, 15),
      5,
    )
    const wrapper = mount(AiUsageHeatmap, { props: { data } })
    const cells = wrapper.findAll('.heatmap-grid .heatmap-cell')
    const hot = cells.find((c) => c.classes().includes('heat-4'))!
    await hot.trigger('mouseenter')
    const tooltip = tooltipEl()
    expect(tooltip).not.toBeNull()
    expect(tooltip!.textContent).toContain('1000') // 500 输入 + 500 输出
    // tooltip 必须挂在 body 上、不能留在 wrap 内：否则会被弹窗的 transform/overflow 吃掉
    expect(wrapper.find('.heatmap-tooltip').exists()).toBe(false)
    // 原生 title 会在光标处盖住自定义 tooltip（只露出日期），故格子不带 title
    expect(hot.attributes('title')).toBeUndefined()
    await hot.trigger('mouseleave')
    expect(tooltipEl()).toBeNull()
    wrapper.unmount()
  })

  it('光标贴右/下边界时提示框翻到另一侧，不超出窗口', async () => {
    const data = buildHeatmap(
      [{ day: '2026-09-14', prompt_tokens: 500, completion_tokens: 500, calls: 3 }],
      new Date(2026, 8, 15),
      5,
    )
    const wrapper = mount(AiUsageHeatmap, { props: { data } })
    const hot = wrapper.findAll('.heatmap-grid .heatmap-cell').find((c) => c.classes().includes('heat-4'))!
    // jsdom 没有布局（尺寸恒为 0），直接给出“贴边时会越界”的尺寸
    const rect = vi
      .spyOn(HTMLElement.prototype, 'getBoundingClientRect')
      .mockReturnValue({ right: 2000, bottom: 2000, width: 200, height: 40, left: 0, top: 0, x: 0, y: 0, toJSON: () => ({}) })
    // 短路 jsdom 的 window.innerWidth（1024）：以 1000×600 窗口验证换算
    const innerW = vi.spyOn(window, 'innerWidth', 'get').mockReturnValue(1000)
    const innerH = vi.spyOn(window, 'innerHeight', 'get').mockReturnValue(600)
    await hot.trigger('mouseenter', { clientX: 990, clientY: 590 })
    await flushPromises()
    const style = (tooltipEl() as HTMLElement).style
    // 990 + 12 + 200 > 1000-4 → 翻到左侧：990 - 200 - 12；同理纵向 590 - 40 - 12
    expect(style.left).toBe('778px')
    expect(style.top).toBe('538px')
    rect.mockRestore()
    innerW.mockRestore()
    innerH.mockRestore()
    wrapper.unmount()
  })
})

describe('todayUsage', () => {
  const today = new Date(2026, 8, 15)

  it('取当日行合计；无当日行（今天还没调用）返回 0', () => {
    const daily = [
      { day: '2026-09-14', prompt_tokens: 100, completion_tokens: 20, calls: 1 },
      { day: '2026-09-15', prompt_tokens: 300, completion_tokens: 50, calls: 4 },
    ]
    expect(todayUsage(daily, today)).toEqual({ tokens: 350, calls: 4 })
    expect(todayUsage(daily.slice(0, 1), today)).toEqual({ tokens: 0, calls: 0 })
    expect(todayUsage([], today)).toEqual({ tokens: 0, calls: 0 })
  })

  it('按本地日匹配，与 toDateKey 同口径', () => {
    expect(todayUsage([{ day: toDateKey(today), prompt_tokens: 7, completion_tokens: 0, calls: 1 }], today)).toEqual({
      tokens: 7,
      calls: 1,
    })
  })
})

describe('heatmapWeeks', () => {
  const today = new Date(2026, 8, 15) // 2026-09-15（周二），本地时区

  it('固定窗口档按窗口近似收窄', () => {
    expect(heatmapWeeks([], 30, today)).toBe(6)
    expect(heatmapWeeks([], 90, today)).toBe(14)
    expect(heatmapWeeks([], 365, today)).toBe(53)
  })

  it('「全部」按最早数据日反推周数，热力图覆盖与汇总同口径', () => {
    // 起点为一个月前：跨度 32 天 → 6 周（firstWeekStart 对齐到首日所在周的周日）
    expect(heatmapWeeks([{ day: '2026-08-15' }], null, today)).toBe(6)
    // 无数据退回 53 周
    expect(heatmapWeeks([], null, today)).toBe(53)

    // 端到端：最早数据日必须出现在「全部」档热力图格子中
    const daily = [{ day: '2026-06-01', prompt_tokens: 10, completion_tokens: 0, calls: 1 }]
    const { weeks } = buildHeatmap(daily, today, heatmapWeeks(daily, null, today))
    expect(weeks.flat().some((c) => c.day === '2026-06-01')).toBe(true)
  })
})

describe('aggregateDonutBySource', () => {
  const row = (over: Partial<AiUsageSourceRow>): AiUsageSourceRow => ({
    source_id: 1,
    label: 'a/b',
    source_type: 'github',
    calls: 1,
    prompt_tokens: 100,
    completion_tokens: 50,
    cache_hit_tokens: 0,
    cache_miss_tokens: 0,
    ...over,
  })

  it('按 tokens 降序、占比正确、无源行由组件文案兜底（label 为空）', () => {
    const segs = aggregateDonutBySource([
      row({ source_id: 1, label: 'small', prompt_tokens: 10, completion_tokens: 0 }),
      row({ source_id: 2, label: 'big', prompt_tokens: 600, completion_tokens: 300 }),
      row({ source_id: null, label: null, prompt_tokens: 90, completion_tokens: 0 }),
    ], '其他')
    expect(segs.map((s) => s.label)).toEqual(['big', '', 'small'])
    expect(segs[0].tokens).toBe(900)
    expect(segs[0].share).toBeCloseTo(0.9, 5)
    // no-source 行（90 tokens）排第二
    expect(segs[1].share).toBeCloseTo(0.09, 5)
    // no-source 行 key 稳定（key 为 no-source，label 留空交组件 t() 兜底）
    expect(segs.find((s) => s.key === 'no-source')?.label).toBe('')
  })

  it('超过 maxSegments 时尾部并入「其他」', () => {
    const rows = Array.from({ length: 10 }, (_, i) =>
      row({ source_id: i + 1, label: `src-${i}`, prompt_tokens: 100, completion_tokens: 0 }),
    )
    const segs = aggregateDonutBySource(rows, '其他', 7)
    expect(segs).toHaveLength(8)
    expect(segs[7].key).toBe('other')
    expect(segs[7].tokens).toBe(300)
  })

  it('全部为 0 时 share=0 不产生 NaN', () => {
    const segs = aggregateDonutBySource([row({ prompt_tokens: 0, completion_tokens: 0 })], '其他')
    expect(segs[0].share).toBe(0)
  })
})

describe('aggregateDonutByAction', () => {
  it('按操作聚合并降序', () => {
    const rows: AiUsageActionRow[] = [
      { action: 'translate', calls: 2, prompt_tokens: 500, completion_tokens: 400 },
      { action: 'summary', calls: 5, prompt_tokens: 200, completion_tokens: 100 },
      { action: 'detect_language', calls: 2, prompt_tokens: 10, completion_tokens: 4 },
    ]
    const segs = aggregateDonutByAction(rows, '其他')
    expect(segs.map((s) => s.key)).toEqual(['translate', 'summary', 'detect_language'])
    expect(segs[0].tokens).toBe(900)
    expect(segs[0].share).toBeCloseTo(900 / 1214, 5)
  })
})

describe('resolveSourceLabels', () => {
  const row = (over: Partial<AiUsageSourceRow>): AiUsageSourceRow => ({
    source_id: 1,
    label: 'a/b',
    source_type: 'github',
    calls: 1,
    prompt_tokens: 100,
    completion_tokens: 50,
    cache_hit_tokens: 0,
    cache_miss_tokens: 0,
    ...over,
  })

  const source = (over: Partial<Source> & Pick<Source, 'id' | 'source_type' | 'owner'>): Source =>
    ({ repo: '', description: null, ...over }) as unknown as Source

  it('youtube/bilibili/HF 组织用可读名，不显示 owner/repo', () => {
    // 后端 label 是 owner/repo 拼串，这三类源 repo 恒为空，会退化成机器 ID
    const rows = [
      row({ source_id: 7, label: 'UCabcdefghijklmnopqrst/', source_type: 'youtube' }),
      row({ source_id: 8, label: '87654321/', source_type: 'bilibili' }),
      row({ source_id: 9, label: 'example-org/', source_type: 'huggingface' }),
      row({ source_id: 10, label: 'microsoft/vscode', source_type: 'github' }),
    ]
    const sources = [
      source({ id: 7, source_type: 'youtube', owner: 'UCabcdefghijklmnopqrst', description: 'YouTube channel: 某频道' }),
      source({ id: 8, source_type: 'bilibili', owner: '87654321', description: '某UP主' }),
      source({ id: 9, source_type: 'huggingface', owner: 'example-org' }),
      source({ id: 10, source_type: 'github', owner: 'microsoft', repo: 'vscode' }),
    ]
    expect(resolveSourceLabels(rows, sources).map((r) => r.label)).toEqual([
      '某频道',
      '某UP主',
      'example-org',
      'microsoft/vscode',
    ])
  })

  it('源已删除 / 无源行 / 源列表加载失败时保留后端 label', () => {
    const rows = [row({ source_id: 404, label: 'ghost/' }), row({ source_id: null, label: null })]
    const sources = [source({ id: 7, source_type: 'youtube', owner: 'UCabc', description: 'ch' })]
    expect(resolveSourceLabels(rows, sources).map((r) => r.label)).toEqual(['ghost/', null])
    expect(resolveSourceLabels(rows, [])).toEqual(rows)
  })
})

describe('buildSourceTsv / formatTokens', () => {
  it('TSV 含表头行 + 数据行，无源行用兜底文案', () => {
    const rows: AiUsageSourceRow[] = [
      {
        source_id: null,
        label: null,
        source_type: null,
        calls: 1,
        prompt_tokens: 3,
        completion_tokens: 1,
        cache_hit_tokens: 0,
        cache_miss_tokens: 0,
      },
      {
        source_id: 9,
        label: 'o/r',
        source_type: 'github',
        calls: 2,
        prompt_tokens: 100,
        completion_tokens: 60,
        cache_hit_tokens: 40,
        cache_miss_tokens: 60,
      },
    ]
    const tsv = buildSourceTsv(['源', '调用'], rows, '（无源）')
    const lines = tsv.split('\n')
    expect(lines).toHaveLength(3)
    expect(lines[0]).toBe('源\t调用')
    expect(lines[1]).toContain('（无源）')
    expect(lines[2]).toBe('o/r\t2\t100\t60\t40\t60\t160')
  })

  it('formatTokens 缩写', () => {
    expect(formatTokens(890)).toBe('890')
    expect(formatTokens(34_500)).toBe('34.5K')
    expect(formatTokens(1_234_567)).toBe('1.2M')
  })

  it('dailyTotalTokens = prompt + completion（缓存命中不重复计）', () => {
    expect(dailyTotalTokens({ prompt_tokens: 100, completion_tokens: 30 })).toBe(130)
  })
})

// toDateKey 冒烟：buildHeatmap 的对齐依赖它（本地时区一致性）
describe('toDateKey（buildHeatmap 依赖）', () => {
  it('YYYY-MM-DD 格式', () => {
    expect(toDateKey(new Date(2026, 8, 5))).toBe('2026-09-05')
  })
})

describe('useAiUsageStats', () => {
  const makeStats = (calls: number): AiUsageStats => ({
    daily: [
      {
        day: '2026-09-15',
        prompt_tokens: calls * 10,
        completion_tokens: calls * 5,
        cache_hit_tokens: 0,
        cache_miss_tokens: 0,
        estimated_tokens: 0,
        calls,
      },
    ],
    by_source: [],
    by_action: [],
  })

  beforeEach(() => {
    getAiUsageStatsMock.mockReset()
    listSourcesMock.mockReset()
  })

  it('快速切换筛选条件时丢弃后发先至的旧响应，不覆盖最新结果', async () => {
    let resolveFirst!: (v: AiUsageStats) => void
    let resolveSecond!: (v: AiUsageStats) => void
    getAiUsageStatsMock
      .mockImplementationOnce(() => new Promise<AiUsageStats>((r) => { resolveFirst = r }))
      .mockImplementationOnce(() => new Promise<AiUsageStats>((r) => { resolveSecond = r }))

    const catalog = useCatalogStore()
    catalog.sourcesLoaded = true

    const scope = effectScope()
    const state = scope.run(() => useAiUsageStats())!

    state.days.value = 30
    await flushPromises()

    resolveSecond(makeStats(2))
    await flushPromises()
    expect(state.totalCalls.value).toBe(2)
    expect(state.loading.value).toBe(false)

    // 第一个慢请求晚到时必须被忽略
    resolveFirst(makeStats(99))
    await flushPromises()
    expect(state.totalCalls.value).toBe(2)
    expect(state.loading.value).toBe(false)
    scope.stop()
  })

  it('复用 catalogStore 已加载的 sources，不重复调用 listSources', async () => {
    getAiUsageStatsMock.mockResolvedValue(makeStats(1))
    const catalog = useCatalogStore()
    catalog.sources = [{ id: 1, source_type: 'github', owner: 'org', repo: 'app' } as unknown as Source]
    catalog.sourcesLoaded = true

    const scope = effectScope()
    const state = scope.run(() => useAiUsageStats())!
    await flushPromises()

    expect(listSourcesMock).not.toHaveBeenCalled()
    expect(state.sources.value).toHaveLength(1)
    scope.stop()
  })
})
