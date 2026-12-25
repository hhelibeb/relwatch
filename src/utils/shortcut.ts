/**
 * 全局快捷键录制与格式化工具。
 *
 * 规范化格式与后端 `src-tauri/src/global_shortcut.rs` 保持一致：
 * - 修饰键顺序：`Ctrl` -> `Alt` -> `Shift` -> `Super`
 * - 主键：单字母 `A`–`Z`、数字 `0`–`9`、功能键 `F1`–`F24`、符号或标准键名
 */

export type ShortcutCaptureResult =
  | { kind: 'ignore' }
  | { kind: 'cancel' }
  | { kind: 'clear' }
  | { kind: 'invalid'; reason: 'modifier_required' | 'unsupported' }
  | { kind: 'shortcut'; value: string }

const MODIFIER_CODES = new Set([
  'ControlLeft',
  'ControlRight',
  'AltLeft',
  'AltRight',
  'ShiftLeft',
  'ShiftRight',
  'MetaLeft',
  'MetaRight',
  'OSLeft',
  'OSRight',
])

const MODIFIER_KEYS = new Set(['Control', 'Alt', 'Shift', 'Meta', 'OS', 'AltGraph'])

const CODE_TO_CANONICAL: Record<string, string> = {
  Backquote: '`',
  Minus: '-',
  Equal: '=',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
  Space: 'Space',
  Tab: 'Tab',
  Enter: 'Enter',
  Backspace: 'Backspace',
  Delete: 'Delete',
  Insert: 'Insert',
  Home: 'Home',
  End: 'End',
  PageUp: 'PageUp',
  PageDown: 'PageDown',
  Pause: 'Pause',
  PrintScreen: 'PrintScreen',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
  Numpad0: 'Numpad0',
  Numpad1: 'Numpad1',
  Numpad2: 'Numpad2',
  Numpad3: 'Numpad3',
  Numpad4: 'Numpad4',
  Numpad5: 'Numpad5',
  Numpad6: 'Numpad6',
  Numpad7: 'Numpad7',
  Numpad8: 'Numpad8',
  Numpad9: 'Numpad9',
  NumpadAdd: 'NumpadAdd',
  NumpadSubtract: 'NumpadSubtract',
  NumpadMultiply: 'NumpadMultiply',
  NumpadDivide: 'NumpadDivide',
  NumpadDecimal: 'NumpadDecimal',
  NumpadEnter: 'NumpadEnter',
}

const KEY_TO_CANONICAL: Record<string, string> = {
  ' ': 'Space',
  Spacebar: 'Space',
  Tab: 'Tab',
  Enter: 'Enter',
  Backspace: 'Backspace',
  Delete: 'Delete',
  Insert: 'Insert',
  Home: 'Home',
  End: 'End',
  PageUp: 'PageUp',
  PageDown: 'PageDown',
  Pause: 'Pause',
  PrintScreen: 'PrintScreen',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
  '`': '`',
  '-': '-',
  '=': '=',
  '[': '[',
  ']': ']',
  '\\': '\\',
  ';': ';',
  "'": "'",
  ',': ',',
  '.': '.',
  '/': '/',
}

const FUNCTION_KEY_RE = /^F([1-9]|1\d|2[0-4])$/i

function resolveMainKey(e: Pick<KeyboardEvent, 'code' | 'key'>): string | null {
  const code = e.code || ''
  if (code) {
    if (/^Key[A-Z]$/.test(code)) return code.slice(3)
    if (/^Digit[0-9]$/.test(code)) return code.slice(5)
    if (FUNCTION_KEY_RE.test(code)) return code.toUpperCase()
    if (code in CODE_TO_CANONICAL) return CODE_TO_CANONICAL[code]
  }

  const key = e.key || ''
  if (/^[a-zA-Z]$/.test(key)) return key.toUpperCase()
  if (/^[0-9]$/.test(key)) return key
  if (FUNCTION_KEY_RE.test(key)) return key.toUpperCase()
  if (key in KEY_TO_CANONICAL) return KEY_TO_CANONICAL[key]

  return null
}

function collectModifiers(
  e: Pick<KeyboardEvent, 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>,
): string[] {
  const mods: string[] = []
  if (e.ctrlKey) mods.push('Ctrl')
  if (e.altKey) mods.push('Alt')
  if (e.shiftKey) mods.push('Shift')
  if (e.metaKey) mods.push('Super')
  return mods
}

/** 录制态实时预览已按下的修饰键（如 `Ctrl + Alt + ...`）。 */
export function formatPendingModifiers(
  e: Pick<KeyboardEvent, 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>,
): string {
  const mods = collectModifiers(e)
  if (mods.length === 0) return ''
  return `${mods.map((m) => formatTokenForPlatform(m)).join(' + ')} + ...`
}

/** 从 KeyboardEvent 捕获一次全局快捷键输入。 */
export function captureShortcutFromEvent(
  e: Pick<KeyboardEvent, 'code' | 'key' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey' | 'isComposing'>,
): ShortcutCaptureResult {
  if (e.isComposing) return { kind: 'ignore' }

  const mods = collectModifiers(e)

  if (mods.length === 0 && (e.key === 'Escape' || e.code === 'Escape')) {
    return { kind: 'cancel' }
  }
  if (
    mods.length === 0 &&
    (e.key === 'Backspace' || e.key === 'Delete' || e.code === 'Backspace' || e.code === 'Delete')
  ) {
    return { kind: 'clear' }
  }
  if (MODIFIER_CODES.has(e.code) || MODIFIER_KEYS.has(e.key)) {
    return { kind: 'ignore' }
  }

  const mainKey = resolveMainKey(e)
  if (!mainKey) {
    return { kind: 'invalid', reason: 'unsupported' }
  }

  if (mods.length === 0 && !FUNCTION_KEY_RE.test(mainKey)) {
    return { kind: 'invalid', reason: 'modifier_required' }
  }

  return {
    kind: 'shortcut',
    value: [...mods, mainKey].join('+'),
  }
}

function detectPlatform(): 'mac' | 'windows' | 'other' {
  if (typeof navigator === 'undefined') return 'other'
  const platform = (navigator.platform || navigator.userAgent || '').toLowerCase()
  if (platform.includes('mac')) return 'mac'
  if (platform.includes('win')) return 'windows'
  return 'other'
}

function formatTokenForPlatform(token: string, platform = detectPlatform()): string {
  if (token === 'Super') {
    if (platform === 'mac') return 'Cmd'
    if (platform === 'windows') return 'Win'
    return 'Super'
  }
  if (token === 'Alt' && platform === 'mac') {
    return 'Option'
  }
  return token
}

/** 将存储格式（如 `Ctrl+Alt+R`）转为面向用户的展示文案（如 `Ctrl + Alt + R`）。 */
export function formatShortcutDisplay(
  shortcut: string,
  platform: 'mac' | 'windows' | 'other' = detectPlatform(),
): string {
  const trimmed = shortcut.trim()
  if (!trimmed) return ''
  return trimmed
    .split('+')
    .map((part) => formatTokenForPlatform(part.trim(), platform))
    .filter(Boolean)
    .join(' + ')
}
