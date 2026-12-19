<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { activeAppMenu, closeActiveContextMenu } from '../../composables/useAppContextMenu'
import { useOverlayEscape } from '../../composables/useOverlayEscape'
import AppContextMenuPanel from './AppContextMenuPanel.vue'

const rootPanelRef = ref<InstanceType<typeof AppContextMenuPanel> | null>(null)

function close(restoreFocus = false) {
  void closeActiveContextMenu({ restoreFocus })
}

// 捕获阶段抢占 Esc：确保在 ReleaseDetailModal 等弹窗内打开菜单时，
// 按 Esc 优先逐级收起子菜单，无子菜单时仅关闭菜单而不穿透关闭弹窗，
// 且通知 useEscapeToTray 当前存在活跃覆盖层。
useOverlayEscape({
  active: () => activeAppMenu.value !== null,
  capture: true,
  preventDefault: true,
  stopPropagation: true,
  onEscape: () => {
    if (rootPanelRef.value?.closeDeepestSubmenu()) return
    close(true)
  },
})

function onGlobalPointerDown(e: Event) {
  const current = activeAppMenu.value
  if (!current) return
  const target = e.target
  if (target instanceof Element && target.closest('.app-ctx-menu')) return
  // 再次点击同一触发按钮时交由随后的 click 执行 toggle 关闭，避免先关后立刻重开
  if (current.toggleEl && target instanceof Node && current.toggleEl.contains(target)) return
  close(false)
}

function onGlobalWheel(e: Event) {
  if (!activeAppMenu.value) return
  const target = e.target
  if (target instanceof Element && target.closest('.app-ctx-menu')) return
  close(false)
}

function onWindowBlur() {
  if (activeAppMenu.value) close(false)
}

onMounted(() => {
  document.addEventListener('pointerdown', onGlobalPointerDown, true)
  document.addEventListener('wheel', onGlobalWheel, { capture: true, passive: true })
  window.addEventListener('blur', onWindowBlur)
})

onUnmounted(() => {
  document.removeEventListener('pointerdown', onGlobalPointerDown, true)
  document.removeEventListener('wheel', onGlobalWheel, true)
  window.removeEventListener('blur', onWindowBlur)
})
</script>

<template>
  <Teleport to="body">
    <Transition name="app-ctx-fade">
      <AppContextMenuPanel
        v-if="activeAppMenu"
        ref="rootPanelRef"
        :key="activeAppMenu.id"
        :items="activeAppMenu.items"
        :position="activeAppMenu.position"
        :auto-focus="Boolean(activeAppMenu.returnFocusEl)"
        @close-all="close"
        @close-self="close(true)"
      />
    </Transition>
  </Teleport>
</template>

<style scoped>
.app-ctx-fade-enter-active {
  transition: opacity var(--dur-hover) var(--ease-out), transform var(--dur-hover) var(--ease-out);
}

.app-ctx-fade-leave-active {
  transition: opacity var(--dur-hover) var(--ease-out);
}

.app-ctx-fade-enter-from {
  opacity: 0;
  transform: scale(0.97);
}

.app-ctx-fade-leave-to {
  opacity: 0;
}
</style>
