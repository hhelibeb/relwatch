const TEXT_INPUT_TYPES = new Set([
  'text',
  'search',
  'number',
  'password',
  'url',
  'email',
  'tel',
  '',
])

function isContentEditableElement(el: HTMLElement): boolean {
  // jsdom 未实现 isContentEditable（恒为 undefined），改判特性与 contentEditable 属性
  const attr = el.getAttribute('contenteditable')
  return attr === '' || attr === 'true' || attr === 'plaintext-only' || el.contentEditable === 'true'
}

export function isTextField(el: Element | null): el is HTMLElement {
  if (!(el instanceof HTMLElement)) return false
  const tag = el.tagName
  if (tag === 'TEXTAREA' || tag === 'SELECT') return true
  if (tag === 'INPUT') {
    return TEXT_INPUT_TYPES.has((el as HTMLInputElement).type.toLowerCase())
  }
  return isContentEditableElement(el)
}

export function isEditableTarget(el: EventTarget | null): boolean {
  if (!(el instanceof HTMLElement)) return false
  const tag = el.tagName
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true
  return isContentEditableElement(el)
}

/**
 * 判定目标元素是否处于主内容区二级视图之外的并行面板（Agent 工作区）、
 * 上层模态对话框或声明自行消费 Esc 的局部控件中。
 */
export function isInExternalOverlayOrPane(el: EventTarget | null = document.activeElement): boolean {
  if (!(el instanceof Element)) return false
  return el.closest('.agent-ws, [role="dialog"], [data-esc-local]') !== null
}

/**
 * 判定当前是否存在覆盖主内容区的全局模态遮罩（如 BaseModal、灯箱、开发者统计面板）。
 * 与并行侧栏（.agent-ws）不同，全局遮罩打开时无论事件落点或焦点在遮罩空白处还是弹窗内，
 * 底层二级视图都不应响应快捷键或鼠标后退侧键。
 */
export function hasOpenModalOverlay(): boolean {
  return document.querySelector('[role="dialog"][aria-modal="true"], .base-modal-overlay, .stats-dev-overlay, .lightbox-stage') !== null
}
