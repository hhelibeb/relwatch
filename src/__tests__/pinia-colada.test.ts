import { describe, it, expect, vi } from 'vitest'
import { defineComponent } from 'vue'
import { getActivePinia } from 'pinia'
import {
  streamedMutation,
  streamedQuery,
  useMutation,
  useQuery,
  useQueryCache,
} from '@pinia/colada'
import { mount } from '@vue/test-utils'
import {
  PINIA_COLADA_OPTIONS,
  createEventStreamIterable,
  invalidateAndCollectErrors,
  queryKeys,
} from '../stores/colada'

describe('Pinia Colada 桌面 IPC 配置与流式状态层', () => {
  it('默认关闭偏 Web 场景的窗口聚焦与断网重连自动重拉', () => {
    expect(PINIA_COLADA_OPTIONS.queryOptions?.refetchOnWindowFocus).toBe(false)
    expect(PINIA_COLADA_OPTIONS.queryOptions?.refetchOnReconnect).toBe(false)
    expect(PINIA_COLADA_OPTIONS.queryOptions?.refetchOnMount).toBe(false)
    expect(PINIA_COLADA_OPTIONS.queryOptions?.staleTime).toBeGreaterThan(0)
  })

  it('queryKeys 生成稳定且可序列化的分层缓存键', () => {
    expect(queryKeys.sources()).toEqual(['catalog', 'sources'])
    expect(queryKeys.releases()).toEqual(['catalog', 'releases'])
    expect(queryKeys.agentConfig()).toEqual(['catalog', 'agent-config'])
    expect(queryKeys.automationRules()).toEqual(['automation', 'rules'])
    expect(queryKeys.automationRuns({ rule_id: 3, status: 'failed', limit: 20, offset: 10 })).toEqual([
      'automation',
      'runs',
      3,
      'failed',
      20,
      10,
    ])
    expect(queryKeys.agentStream('ws-1')).toEqual(['agent', 'stream', 'ws-1'])
  })

  it('invalidateAndCollectErrors 收集 v2.0 invalidateQueries 不再 reject 的 refetch 错误', async () => {
    let shouldFail = false
    let queryResult!: ReturnType<typeof useQuery<string[]>>
    const Comp = defineComponent({
      template: '<div />',
      setup() {
        queryResult = useQuery({
          key: queryKeys.sources(),
          query: async () => {
            if (shouldFail) throw new Error('ipc-boom')
            return ['ok']
          },
        })
        return {}
      },
    })

    const wrapper = mount(Comp)
    const queryCache = useQueryCache(getActivePinia())

    await vi.waitFor(() => {
      expect(queryResult.data.value).toEqual(['ok'])
    })

    shouldFail = true
    const errors = await invalidateAndCollectErrors(queryCache, { key: queryKeys.catalog })
    expect(errors).toHaveLength(1)
    expect((errors[0] as Error).message).toBe('ipc-boom')
    wrapper.unmount()
  })

  it('createEventStreamIterable 接入 streamedQuery 按块增量归约并正确清理监听', async () => {
    const unlisten = vi.fn()
    let emitChunk: ((chunk: string) => void) | null = null
    let emitDone: (() => void) | null = null
    let queryResult!: {
      data: { value: string | undefined }
      asyncStatus: { value: string }
    }

    const Comp = defineComponent({
      template: '<div />',
      setup() {
        queryResult = useQuery({
          key: queryKeys.agentStream('s1'),
          query: streamedQuery({
            initialValue: '',
            reducer: (acc: string, chunk: string) => acc + chunk,
            stream: ({ signal }) =>
              createEventStreamIterable<string>(
                {
                  subscribe({ onChunk, onDone }) {
                    emitChunk = onChunk
                    emitDone = onDone
                    return unlisten
                  },
                },
                signal,
              ),
          }),
        })
        return {}
      },
    })

    const wrapper = mount(Comp)

    await vi.waitFor(() => {
      expect(emitChunk).not.toBeNull()
    })

    emitChunk!('Hello ')
    await vi.waitFor(() => {
      expect(queryResult.data.value).toBe('Hello ')
    })
    expect(queryResult.asyncStatus.value).toBe('loading')

    emitChunk!('RelWatch')
    emitDone!()
    await vi.waitFor(() => {
      expect(queryResult.data.value).toBe('Hello RelWatch')
      expect(queryResult.asyncStatus.value).toBe('idle')
    })
    expect(unlisten).toHaveBeenCalledTimes(1)
    wrapper.unmount()
  })

  it('createEventStreamIterable 接入 streamedMutation 支持 AbortSignal 取消与错误传播', async () => {
    const unlisten = vi.fn()
    let emitChunk: ((chunk: string) => void) | null = null
    let emitError: ((err: unknown) => void) | null = null
    const controller = new AbortController()
    let streamMut!: ReturnType<typeof useMutation<string[], string>>
    let errMut!: ReturnType<typeof useMutation<string[], void>>

    const Comp = defineComponent({
      template: '<div />',
      setup() {
        streamMut = useMutation({
          mutation: streamedMutation({
            stream: (_prompt: string) =>
              createEventStreamIterable<string>(
                {
                  subscribe({ onChunk }) {
                    emitChunk = onChunk
                    return unlisten
                  },
                },
                controller.signal,
              ),
          }),
        })
        errMut = useMutation({
          mutation: streamedMutation({
            stream: () =>
              createEventStreamIterable<string>({
                subscribe({ onError }) {
                  emitError = onError
                  return unlisten
                },
              }),
          }),
        })
        return {}
      },
    })

    const wrapper = mount(Comp)

    const runPromise = streamMut.mutateAsync('summarize')
    await vi.waitFor(() => {
      expect(emitChunk).not.toBeNull()
    })

    emitChunk!('part-1')
    await vi.waitFor(() => {
      expect(streamMut.data.value).toEqual(['part-1'])
    })

    controller.abort()
    const finalChunks = await runPromise
    expect(finalChunks).toEqual(['part-1'])
    expect(unlisten).toHaveBeenCalledTimes(1)

    const errPromise = errMut.mutateAsync()
    await vi.waitFor(() => {
      expect(emitError).not.toBeNull()
    })
    emitError!(new Error('stream-failed'))
    await expect(errPromise).rejects.toThrow('stream-failed')
    wrapper.unmount()
  })
})
