import type { PiniaColadaOptions, QueryCache, UseQueryEntryFilter } from '@pinia/colada'
import type { AutomationRunFilter } from '../api/automation'

/**
 * Tauri 本地 IPC 场景下的 Pinia Colada 全局默认配置：
 * 本地 IPC 延迟极低且状态刷新由后端事件桥驱动，关闭偏 Web 场景的窗口聚焦与断网重连自动重拉。
 */
export const PINIA_COLADA_OPTIONS: PiniaColadaOptions = {
  queryOptions: {
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    refetchOnMount: false,
    staleTime: 30_000,
  },
}

export const queryKeys = {
  catalog: ['catalog'] as const,
  sources: () => ['catalog', 'sources'] as const,
  releases: () => ['catalog', 'releases'] as const,
  agentConfig: () => ['catalog', 'agent-config'] as const,
  automation: ['automation'] as const,
  automationRules: () => ['automation', 'rules'] as const,
  automationRuns: (filter: AutomationRunFilter) =>
    [
      'automation',
      'runs',
      filter.rule_id ?? null,
      filter.status ?? null,
      filter.limit ?? 50,
      filter.offset ?? 0,
    ] as const,
  agentStream: (sessionKey: string) => ['agent', 'stream', sessionKey] as const,
}

/**
 * Pinia Colada v2.0 起 `queryCache.invalidateQueries()` 在 refetch 失败时不再 reject，
 * 而是把错误写回各自 entry 的 `state.value.error`。统一经此封装收集失败项，避免静默吞错。
 */
export async function invalidateAndCollectErrors(
  queryCache: QueryCache,
  filters?: UseQueryEntryFilter,
): Promise<unknown[]> {
  await queryCache.invalidateQueries(filters)
  const errors: unknown[] = []
  for (const entry of queryCache.getEntries(filters)) {
    if (entry.state.value.status === 'error' && entry.state.value.error != null) {
      errors.push(entry.state.value.error)
    }
  }
  return errors
}

export interface StreamEventSource<TChunk> {
  /** 注册事件监听，返回取消订阅函数；通过 onChunk/onDone/onError 推入流事件。 */
  subscribe: (handlers: {
    onChunk: (chunk: TChunk) => void
    onDone: () => void
    onError: (err: unknown) => void
  }) => (() => void) | Promise<() => void>
}

/**
 * 把回调型 Tauri IPC 流事件适配为标准 `AsyncIterable`，供 `@pinia/colada` v2.0 的
 * `streamedQuery()` / `streamedMutation()` 消费，并支持通过 `AbortSignal` 立即停止并释放监听。
 */
export function createEventStreamIterable<TChunk>(
  source: StreamEventSource<TChunk>,
  signal?: AbortSignal,
): AsyncIterable<TChunk> {
  return {
    [Symbol.asyncIterator]() {
      const queue: TChunk[] = []
      let waiting: {
        resolve: (result: IteratorResult<TChunk>) => void
        reject: (err: unknown) => void
      } | null = null
      let done = false
      let failed = false
      let failureError: unknown = null
      let unlisten: (() => void) | null = null
      let started = false

      const cleanup = () => {
        if (unlisten) {
          const fn = unlisten
          unlisten = null
          fn()
        }
        if (signal) {
          signal.removeEventListener('abort', handleAbort)
        }
      }

      const finish = () => {
        if (done) return
        done = true
        cleanup()
        if (waiting) {
          const w = waiting
          waiting = null
          w.resolve({ value: undefined, done: true })
        }
      }

      const fail = (err: unknown) => {
        if (done) return
        done = true
        failed = true
        failureError = err
        cleanup()
        if (waiting) {
          const w = waiting
          waiting = null
          w.reject(err)
        }
      }

      const handleAbort = () => {
        finish()
      }

      const start = async () => {
        if (started) return
        started = true
        if (signal?.aborted) {
          finish()
          return
        }
        signal?.addEventListener('abort', handleAbort, { once: true })
        try {
          const off = await source.subscribe({
            onChunk(chunk) {
              if (done) return
              if (waiting) {
                const w = waiting
                waiting = null
                w.resolve({ value: chunk, done: false })
              } else {
                queue.push(chunk)
              }
            },
            onDone: finish,
            onError: fail,
          })
          if (done) {
            off()
          } else {
            unlisten = off
          }
        } catch (err) {
          fail(err)
        }
      }

      return {
        async next(): Promise<IteratorResult<TChunk>> {
          await start()
          if (queue.length > 0) {
            return { value: queue.shift() as TChunk, done: false }
          }
          if (failed) {
            failed = false
            throw failureError
          }
          if (done) {
            return { value: undefined, done: true }
          }
          return new Promise<IteratorResult<TChunk>>((resolve, reject) => {
            waiting = { resolve, reject }
          })
        },
        async return(): Promise<IteratorResult<TChunk>> {
          finish()
          return { value: undefined, done: true }
        },
      }
    },
  }
}
