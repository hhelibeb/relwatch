const TOAST_MIN_DURATION = 2600
const TOAST_MAX_DURATION = 6000

export function toastDuration(message: string): number {
  const n = [...message].length
  return Math.min(TOAST_MAX_DURATION, Math.max(TOAST_MIN_DURATION, 1200 + n * 175))
}
