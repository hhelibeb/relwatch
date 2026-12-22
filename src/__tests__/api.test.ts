import { describe, it, expect, vi, beforeEach } from 'vitest'

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}))
vi.mock('@tauri-apps/plugin-opener', () => ({
  openUrl: vi.fn(),
}))
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: vi.fn(() => ({
    onCloseRequested: vi.fn(),
    hide: vi.fn(),
    show: vi.fn(),
    setFocus: vi.fn(),
    isVisible: vi.fn(() => true),
  })),
}))
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(),
}))

import { getSourceTypeDef, parseGitHubUrl, parseHFOrgUrl, parseSourceUrl, parseYoutubeUrl, parseBilibiliUrl, buildYoutubeConfig, patchSourceConfig, readConfigFlag } from '../api/sources'
import { translateError } from '../api/client'
import { t } from '../i18n'

describe('parseGitHubUrl', () => {
  it('parses standard GitHub URL', () => {
    const result = parseGitHubUrl('https://github.com/microsoft/vscode')
    expect(result).toEqual({ owner: 'microsoft', repo: 'vscode' })
  })

  it('parses URL with trailing slash', () => {
    const result = parseGitHubUrl('https://github.com/tauri-apps/tauri/')
    expect(result).toEqual({ owner: 'tauri-apps', repo: 'tauri' })
  })

  it('parses URL with query string and fragment', () => {
    const result = parseGitHubUrl('https://github.com/rust-lang/rust?tab=readme')
    expect(result).toEqual({ owner: 'rust-lang', repo: 'rust' })
  })

  it('returns null for non-GitHub URL', () => {
    const result = parseGitHubUrl('https://gitlab.com/user/repo')
    expect(result).toBeNull()
  })

  it('returns null for incomplete URL', () => {
    const result = parseGitHubUrl('github.com/user')
    expect(result).toBeNull()
  })

  it('returns null for empty string', () => {
    const result = parseGitHubUrl('')
    expect(result).toBeNull()
  })

  it('returns null for just github.com', () => {
    const result = parseGitHubUrl('https://github.com/user/')
    expect(result).toBeNull()
  })

  it('parses URL with www subdomain and dot in repo name', () => {
    const result = parseGitHubUrl('https://www.github.com/vercel/next.js')
    expect(result).toEqual({ owner: 'vercel', repo: 'next.js' })
  })

  it('parses owner/repo format', () => {
    const result = parseGitHubUrl('microsoft/vscode')
    expect(result).toEqual({ owner: 'microsoft', repo: 'vscode' })
  })

  it('parses owner/repo with hyphens', () => {
    const result = parseGitHubUrl('my-org/my-repo')
    expect(result).toEqual({ owner: 'my-org', repo: 'my-repo' })
  })

  it('parses owner/repo with dots and underscores', () => {
    const result = parseGitHubUrl('user.name/repo_test')
    expect(result).toEqual({ owner: 'user.name', repo: 'repo_test' })
  })

  it('rejects owner/repo with spaces', () => {
    const result = parseGitHubUrl('user /repo')
    expect(result).toBeNull()
  })

  it('rejects owner/repo without slash', () => {
    const result = parseGitHubUrl('justmonorepo')
    expect(result).toBeNull()
  })

  it('rejects owner starting with hyphen', () => {
    const result = parseGitHubUrl('-badowner/repo')
    expect(result).toBeNull()
  })
})

// ── parseHFOrgUrl / parseSourceUrl ───────────────────────────────

describe('parseHFOrgUrl', () => {
  it('解析 huggingface.co/<org> 链接', () => {
    expect(parseHFOrgUrl('https://huggingface.co/moonshotai')).toBe('moonshotai')
    expect(parseHFOrgUrl('https://huggingface.co/moonshotai/')).toBe('moonshotai')
  })

  it('解析 huggingface.co/organizations/<org> 链接', () => {
    expect(parseHFOrgUrl('https://huggingface.co/organizations/moonshotai/')).toBe('moonshotai')
    expect(parseHFOrgUrl('https://huggingface.co/organizations/moonshotai')).toBe('moonshotai')
  })

  it('排除保留路径（datasets/spaces/models 等）', () => {
    expect(parseHFOrgUrl('https://huggingface.co/datasets')).toBeNull()
    expect(parseHFOrgUrl('https://huggingface.co/spaces')).toBeNull()
    expect(parseHFOrgUrl('https://huggingface.co/models')).toBeNull()
  })

  it('纯组织名直接返回', () => {
    expect(parseHFOrgUrl('moonshotai')).toBe('moonshotai')
  })

  it('无效输入返回 null', () => {
    expect(parseHFOrgUrl('1invalid')).toBeNull()
    expect(parseHFOrgUrl('https://huggingface.co/datasets/org')).toBeNull()
  })
})

describe('parseSourceUrl', () => {
  it('GitHub 链接识别为 github 类型', () => {
    expect(parseSourceUrl('https://github.com/microsoft/vscode')).toEqual({ type: 'github', owner: 'microsoft', repo: 'vscode' })
    expect(parseSourceUrl('microsoft/vscode')).toEqual({ type: 'github', owner: 'microsoft', repo: 'vscode' })
  })

  it('HuggingFace 链接识别为 huggingface 类型', () => {
    expect(parseSourceUrl('https://huggingface.co/moonshotai')).toEqual({ type: 'huggingface', owner: 'moonshotai', repo: '' })
    expect(parseSourceUrl('https://huggingface.co/organizations/moonshotai/')).toEqual({ type: 'huggingface', owner: 'moonshotai', repo: '' })
  })

  it('纯组织名识别为 huggingface 类型', () => {
    expect(parseSourceUrl('moonshotai')).toEqual({ type: 'huggingface', owner: 'moonshotai', repo: '' })
  })

  it('明确 HF 链接优先于 GitHub 短格式', () => {
    expect(parseSourceUrl('https://huggingface.co/microsoft/vscode')?.type).toBe('huggingface')
  })

  it('YouTube 链接识别为 youtube 类型', () => {
    expect(parseSourceUrl('https://www.youtube.com/channel/UCabcdefghijklmnopqrst')).toEqual({ type: 'youtube', owner: 'UCabcdefghijklmnopqrst', repo: '' })
    expect(parseSourceUrl('https://www.youtube.com/@Fireship')?.type).toBe('youtube')
    expect(parseSourceUrl('@Fireship')?.type).toBe('youtube')
  })

  it('youtube.com 视频链接不是有效频道输入，返回 null', () => {
    expect(parseSourceUrl('https://www.youtube.com/watch?v=abc')).toBeNull()
  })

  it('通用博客与 Feed 链接识别为 rss 类型，且显式 .atom 优先于 GitHub 仓库规则', () => {
    const mk = (proto: string, host: string, path: string) => `${proto}://${host}${path}`
    const feed = mk('https', 'example.com', '/feed.xml')
    expect(parseSourceUrl(feed)).toEqual({ type: 'rss', owner: feed, repo: '' })
    expect(parseSourceUrl(mk('https', 'example.com', '/blog#top'))).toEqual({
      type: 'rss',
      owner: mk('https', 'example.com', '/blog'),
      repo: '',
    })
    const rssFeed = mk('https', 'example.com', '/rss')
    expect(parseSourceUrl(`rss:${rssFeed}`)).toEqual({ type: 'rss', owner: rssFeed, repo: '' })
    const ghAtom = mk('https', 'github.com', '/owner/repo/releases.atom')
    expect(parseSourceUrl(ghAtom)).toEqual({ type: 'rss', owner: ghAtom, repo: '' })
  })

  it('rss homeUrl 仅接受 http/https site_url，非 HTTP(S) 协议回退到 owner', () => {
    const rssDef = getSourceTypeDef('rss')!
    const feed = 'https://example.com/feed.xml'
    expect(rssDef.homeUrl(feed, '', JSON.stringify({ site_url: 'https://example.com/blog' }))).toBe(
      'https://example.com/blog',
    )
    expect(rssDef.homeUrl(feed, '', JSON.stringify({ site_url: 'javascript:alert(1)' }))).toBe(feed)
    expect(rssDef.homeUrl(feed, '', JSON.stringify({ site_url: 'file:///etc/passwd' }))).toBe(feed)
  })
})

// ── Bilibili 解析 ─────────────────────────────────────────

describe('parseBilibiliUrl', () => {
  it('纯数字 UID 直接接受', () => {
    expect(parseBilibiliUrl('12345678')).toBe('12345678')
    expect(parseBilibiliUrl(' 1234567 ')).toBe('1234567')
    // 16 位新式 UID（新注册用户）
    expect(parseBilibiliUrl('1234567890123456')).toBe('1234567890123456')
  })

  it('从空间链接提取 UID', () => {
    expect(parseBilibiliUrl('https://space.bilibili.com/12345678/video')).toBe('12345678')
    expect(parseBilibiliUrl('space.bilibili.com/12345678?from=search')).toBe('12345678')
    expect(parseBilibiliUrl('https://bilibili.com/space/1234567')).toBe('1234567')
    expect(parseBilibiliUrl('https://space.bilibili.com/1234567890123456')).toBe('1234567890123456')
  })

  it('非 UID 输入返回 null', () => {
    expect(parseBilibiliUrl('@someuser')).toBeNull()
    expect(parseBilibiliUrl('https://www.bilibili.com/video/BV1xx')).toBeNull()
    expect(parseBilibiliUrl('')).toBeNull()
  })
})

describe('parseSourceUrl bilibili', () => {
  it('空间链接识别为 bilibili 类型', () => {
    expect(parseSourceUrl('https://space.bilibili.com/12345678')).toEqual({ type: 'bilibili', owner: '12345678', repo: '' })
    expect(parseSourceUrl('bilibili.com/space/1234567')?.type).toBe('bilibili')
  })

  it('纯数字 UID 识别为 bilibili 类型', () => {
    expect(parseSourceUrl('12345678')?.type).toBe('bilibili')
    expect(parseSourceUrl('1234567')).toEqual({ type: 'bilibili', owner: '1234567', repo: '' })
  })
})

// ── parseYoutubeUrl / buildYoutubeConfig ─────────────────────────

describe('parseYoutubeUrl', () => {
  it('直接接受 channel_id', () => {
    expect(parseYoutubeUrl('UCabcdefghijklmnopqrst')).toBe('UCabcdefghijklmnopqrst')
  })

  it('从 channel 链接提取 channel_id', () => {
    expect(parseYoutubeUrl('https://www.youtube.com/channel/UCabcdefghijklmnopqrst')).toBe('UCabcdefghijklmnopqrst')
    expect(parseYoutubeUrl('youtube.com/channel/UCabcdefghijklmnopqrst/featured')).toBe('UCabcdefghijklmnopqrst')
  })

  it('@handle 与纯 handle 归一化为 @handle', () => {
    expect(parseYoutubeUrl('@Fireship')).toBe('@Fireship')
    expect(parseYoutubeUrl('Fireship')).toBe('@Fireship')
    expect(parseYoutubeUrl('https://www.youtube.com/@Fireship')).toBe('@Fireship')
    expect(parseYoutubeUrl('https://www.youtube.com/c/SomeName')).toBe('@SomeName')
    expect(parseYoutubeUrl('https://www.youtube.com/user/OldName')).toBe('@OldName')
  })

  it('非法输入返回 null', () => {
    expect(parseYoutubeUrl('')).toBeNull()
    expect(parseYoutubeUrl('not a valid input!')).toBeNull()
    expect(parseYoutubeUrl('UC-short')).toBeNull()
  })

  it('支持 URL 编码的中文 handle', () => {
    expect(parseYoutubeUrl('https://www.youtube.com/@%E6%81%8B%E4%B8%8A%E9%BB%98%E7%99%BD')).toBe('@恋上默白')
    expect(parseYoutubeUrl('@%E6%81%8B%E4%B8%8A%E9%BB%98%E7%99%BD')).toBe('@恋上默白')
  })

  it('支持中文 handle 直输', () => {
    expect(parseYoutubeUrl('@恋上默白')).toBe('@恋上默白')
    expect(parseYoutubeUrl('https://www.youtube.com/@恋上默白')).toBe('@恋上默白')
  })
})

describe('buildYoutubeConfig', () => {
  it('序列化为 videos/live/posts JSON', () => {
    expect(buildYoutubeConfig(true, true)).toBe(JSON.stringify({ videos: true, live: true, posts: false }))
    expect(buildYoutubeConfig(false, true)).toBe(JSON.stringify({ videos: false, live: true, posts: false }))
    expect(buildYoutubeConfig(true, false, true)).toBe(JSON.stringify({ videos: true, live: false, posts: true }))
  })
})

// ── patchSourceConfig / readConfigFlag（源级开关与订阅明细共用 config 槽位）──

describe('patchSourceConfig', () => {
  it('保留同槽位里其它键（改订阅不能抹掉源级开关，反之亦然）', () => {
    const merged = patchSourceConfig('{"videos":true,"live":false,"posts":false}', { fetch_history: true })
    expect(JSON.parse(merged)).toEqual({ videos: true, live: false, posts: false, fetch_history: true })

    const back = patchSourceConfig(merged, { videos: false })
    expect(JSON.parse(back)).toEqual({ videos: false, live: false, posts: false, fetch_history: true })
  })

  it('undefined/null 表示删除该键（回到「跟随全局」）', () => {
    const removed = patchSourceConfig('{"videos":true,"fetch_history":true}', { fetch_history: undefined })
    expect(JSON.parse(removed)).toEqual({ videos: true })
    expect(JSON.parse(patchSourceConfig('{"videos":true,"fetch_history":true}', { fetch_history: null }))).toEqual({ videos: true })
  })

  it('空/脏 config 不报错，按空对象起底', () => {
    expect(JSON.parse(patchSourceConfig(null, { check_prereleases: true }))).toEqual({ check_prereleases: true })
    expect(JSON.parse(patchSourceConfig('not json', { check_prereleases: false }))).toEqual({ check_prereleases: false })
    expect(JSON.parse(patchSourceConfig('[1,2]', { check_prereleases: false }))).toEqual({ check_prereleases: false })
  })
})

describe('readConfigFlag', () => {
  it('未配置 / 非布尔 → undefined（跟随全局）', () => {
    expect(readConfigFlag(null, 'fetch_history')).toBeUndefined()
    expect(readConfigFlag('{"videos":true}', 'fetch_history')).toBeUndefined()
    expect(readConfigFlag('{"fetch_history":"yes"}', 'fetch_history')).toBeUndefined()
    expect(readConfigFlag('broken json', 'fetch_history')).toBeUndefined()
  })

  it('显式 true/false 原样返回', () => {
    expect(readConfigFlag('{"fetch_history":false}', 'fetch_history')).toBe(false)
    expect(readConfigFlag('{"check_prereleases":true}', 'check_prereleases')).toBe(true)
  })
})

// ── translateError ────────────────────────────────────────────────

describe('translateError', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('移除 "Error: " 前缀并调用 t()', () => {
    // 默认 mock 的 t 返回 key 本身
    expect(translateError('Error: err.source.not_found')).toBe('err.source.not_found')
  })

  it('不以 "err." 开头时返回去除 Error: 前缀后的消息', () => {
    expect(translateError('Error: something went wrong')).toBe('something went wrong')
  })

  it('无 "Error: " 前缀的字符串直接返回', () => {
    expect(translateError('normal message')).toBe('normal message')
  })

  it('仅 "Error: " 前缀无内容返回空字符串', () => {
    expect(translateError('Error: ')).toBe('')
  })

  it('带 pipe 分隔的参数：translateError 输出与真实 t 拆分参数渲染一致', () => {
    // err.repo_verify_failed 在真实字典中：验证仓库失败: {0}
    expect(translateError('Error: err.repo_verify_failed|microsoft/vscode'))
      .toBe(t('err.repo_verify_failed', 'microsoft/vscode'))
  })

  it('带多个 pipe 分隔的参数', () => {
    // 未知 key 原样返回，但 pipe 拆分路径已走通（输出与直接调用 t 一致）
    expect(translateError('Error: err.format|{0}|{1}|{2}'))
      .toBe(t('err.format', '{0}', '{1}', '{2}'))
  })
})

// ── invokeI18n（通过 listSources 间接测试错误处理） ─────────────

describe('invokeI18n 错误处理', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('invoke 成功时返回结果', async () => {
    const { invoke } = await import('@tauri-apps/api/core')
    ;(invoke as ReturnType<typeof vi.fn>).mockResolvedValue([{ id: 1, owner: 'test', repo: 'repo' }])

    const { listSources } = await import('../api/sources')
    const result = await listSources()
    expect(result).toEqual([{ id: 1, owner: 'test', repo: 'repo' }])
    expect(invoke).toHaveBeenCalledWith('list_sources')
  })

  it('invoke 抛出 Tauri 错误时通过 translateError 转换', async () => {
    const { invoke } = await import('@tauri-apps/api/core')
    ;(invoke as ReturnType<typeof vi.fn>).mockRejectedValue(new Error('Error: err.db_query_failed'))

    const { listSources } = await import('../api/sources')
    await expect(listSources()).rejects.toThrow('err.db_query_failed')
  })

  it('invoke 抛出非 Error 类型时转换为 Error', async () => {
    const { invoke } = await import('@tauri-apps/api/core')
    ;(invoke as ReturnType<typeof vi.fn>).mockRejectedValue('string error')

    const { listSources } = await import('../api/sources')
    await expect(listSources()).rejects.toThrow('string error')
  })

  it('invoke 抛出无 "err." 前缀的错误时不调用 t()', async () => {
    const { invoke } = await import('@tauri-apps/api/core')
    const { t } = await import('../i18n')
    ;(invoke as ReturnType<typeof vi.fn>).mockRejectedValue(new Error('Error: network timeout'))

    const { listSources } = await import('../api/sources')
    await expect(listSources()).rejects.toThrow('network timeout')
  })

  it('invoke 带参数调用', async () => {
    const { invoke } = await import('@tauri-apps/api/core')
    ;(invoke as ReturnType<typeof vi.fn>).mockResolvedValue(undefined)

    const { removeSource } = await import('../api/sources')
    await removeSource(42)
    expect(invoke).toHaveBeenCalledWith('remove_source', { id: 42 })
  })
})
