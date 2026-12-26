<script setup lang="ts">
import { computed, nextTick, onUpdated, ref, watch } from 'vue'
import { isTransientUiInvalidated } from '../../composables/contextMenuBus'

const VIEWPORT_MARGIN = 12
const CURSOR_OFFSET = 12
const ANCHOR_OFFSET = 6

const props = withDefaults(
  defineProps<{
    visible: boolean
    text?: string
    x?: number
    y?: number
    anchorEl?: HTMLElement | null
    maxWidth?: number
    elevated?: boolean
    tooltipClass?: string
  }>(),
  {
    text: '',
    x: undefined,
    y: undefined,
    anchorEl: null,
    maxWidth: 420,
    elevated: false,
    tooltipClass: '',
  },
)

const tipEl = ref<HTMLElement | null>(null)
const pos = ref({ left: 0, top: 0 })

const shouldShow = computed(() => props.visible && !isTransientUiInvalidated())

function computePosition() {
  const vw = window.innerWidth
  const vh = window.innerHeight
  const el = tipEl.value
  const width = el?.offsetWidth || Math.min(props.maxWidth, Math.max(0, vw - VIEWPORT_MARGIN * 2))
  const height = el?.offsetHeight || 40

  let left = VIEWPORT_MARGIN
  let top = VIEWPORT_MARGIN

  if (props.anchorEl) {
    const rect = props.anchorEl.getBoundingClientRect()
    left = rect.left
    top = rect.bottom + ANCHOR_OFFSET
    if (top + height > vh - VIEWPORT_MARGIN && rect.top - height - ANCHOR_OFFSET >= VIEWPORT_MARGIN) {
      top = rect.top - height - ANCHOR_OFFSET
    }
  } else if (props.x !== undefined && props.y !== undefined) {
    left = props.x + CURSOR_OFFSET
    if (left + width > vw - VIEWPORT_MARGIN && props.x - width - CURSOR_OFFSET >= VIEWPORT_MARGIN) {
      left = props.x - width - CURSOR_OFFSET
    }
    top = props.y + CURSOR_OFFSET
    if (top + height > vh - VIEWPORT_MARGIN && props.y - height - CURSOR_OFFSET >= VIEWPORT_MARGIN) {
      top = props.y - height - CURSOR_OFFSET
    }
  }

  left = Math.max(VIEWPORT_MARGIN, Math.min(left, vw - width - VIEWPORT_MARGIN))
  top = Math.max(VIEWPORT_MARGIN, Math.min(top, vh - height - VIEWPORT_MARGIN))
  if (pos.value.left !== left || pos.value.top !== top) {
    pos.value = { left, top }
  }
}

watch(
  () => [shouldShow.value, props.x, props.y, props.anchorEl, props.text, props.maxWidth],
  () => {
    if (!shouldShow.value) return
    computePosition()
    void nextTick(() => computePosition())
  },
  { immediate: true },
)

onUpdated(() => {
  if (shouldShow.value) computePosition()
})

const tooltipStyle = computed(() => ({
  left: `${pos.value.left}px`,
  top: `${pos.value.top}px`,
  maxWidth: `min(${props.maxWidth}px, calc(100vw - ${VIEWPORT_MARGIN * 2}px))`,
  zIndex: props.elevated ? 'var(--z-popover-modal)' : 'var(--z-popover)',
}))
</script>

<template>
  <Teleport to="body">
    <div
      v-if="shouldShow"
      ref="tipEl"
      class="base-tooltip"
      :class="tooltipClass"
      :style="tooltipStyle"
      role="tooltip"
    >
      <slot>{{ text }}</slot>
    </div>
  </Teleport>
</template>

<style>
:where(.base-tooltip) {
  position: fixed;
  /* 按自然宽度排版，避免 left 贴近右边缘时被视口挤窄后才触发翻转测量 */
  width: max-content;
  box-sizing: border-box;
  padding: 6px 10px;
  background: var(--surface);
  color: var(--text);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  box-shadow: var(--shadow-md);
  font-size: var(--fs-meta);
  line-height: 1.5;
  pointer-events: none;
  overflow-wrap: anywhere;
}
</style>
