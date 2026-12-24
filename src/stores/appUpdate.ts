import { defineStore } from 'pinia'
import { useAppUpdate } from '../composables/useAppUpdate'
import { useSettingsStore } from './settings'
import { useUiStore } from './ui'

export const AUTO_UPDATE_STARTUP_DELAY_MS = 15_000
export const AUTO_UPDATE_INTERVAL_MS = 6 * 60 * 60 * 1000

export const useAppUpdateStore = defineStore('appUpdate', () => {
  const settingsStore = useSettingsStore()
  const ui = useUiStore()

  const update = useAppUpdate(
    () => ({
      mode: settingsStore.settings.proxy_mode,
      url: settingsStore.settings.proxy_url.trim(),
    }),
    () => {
      ui.scheduleRefreshLogs()
    },
  )

  let startupTimer: ReturnType<typeof setTimeout> | null = null
  let periodicTimer: ReturnType<typeof setInterval> | null = null
  let autoScheduleActive = false

  function stopAutoCheckSchedule(): void {
    if (startupTimer !== null) {
      clearTimeout(startupTimer)
      startupTimer = null
    }
    if (periodicTimer !== null) {
      clearInterval(periodicTimer)
      periodicTimer = null
    }
    autoScheduleActive = false
  }

  /**
   * 同步自动静默检查调度器：
   * - dev 构建不支持 updater，直接保持关闭；
   * - 开启后延迟 15s 首次静默检查，并每 6 小时定期静默检查；
   * - 用户关闭开关时立即停止所有待执行定时器。
   */
  function syncAutoCheckSchedule(enabled: boolean, isDev = import.meta.env.DEV): void {
    if (!enabled || isDev) {
      stopAutoCheckSchedule()
      return
    }
    if (autoScheduleActive) return
    autoScheduleActive = true
    startupTimer = setTimeout(() => {
      startupTimer = null
      void update.checkForUpdate({ silent: true })
    }, AUTO_UPDATE_STARTUP_DELAY_MS)
    periodicTimer = setInterval(() => {
      void update.checkForUpdate({ silent: true })
    }, AUTO_UPDATE_INTERVAL_MS)
  }

  return {
    ...update,
    syncAutoCheckSchedule,
    stopAutoCheckSchedule,
  }
})
