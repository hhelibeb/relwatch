<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { t } from '../../i18n'
import { useUiStore } from '../../stores/ui'
import {
  searchSettings,
  type SettingGateState,
  type SettingSearchMatch,
} from './settingsCatalog'

const props = defineProps<{
  gateState: SettingGateState
}>()

const emit = defineEmits<{
  select: [match: SettingSearchMatch]
}>()

const ui = useUiStore()
const rootRef = ref<HTMLElement | null>(null)
const inputRef = ref<HTMLInputElement | null>(null)
const listRef = ref<HTMLElement | null>(null)

const query = ref('')
const open = ref(false)
const activeIndex = ref(0)

const matches = computed(() => searchSettings(query.value, props.gateState))
const showPopover = computed(() => open.value && query.value.trim().length > 0)

const unregisterOverlay = ui.registerOverlayActive(() => showPopover.value)
let closerAttached = false
let outsideListenerActive = false

function onOutsideMouseDown(e: MouseEvent) {
  const target = e.target as Node | null
  if (rootRef.value && target && rootRef.value.contains(target)) return
  closePopover()
}

function attachPopoverGuards() {
  if (!closerAttached) {
    ui.registerCloser(closePopover)
    closerAttached = true
  }
  if (!outsideListenerActive) {
    document.addEventListener('mousedown', onOutsideMouseDown)
    outsideListenerActive = true
  }
}

function detachPopoverGuards() {
  if (closerAttached) {
    ui.unregisterCloser(closePopover)
    closerAttached = false
  }
  if (outsideListenerActive) {
    document.removeEventListener('mousedown', onOutsideMouseDown)
    outsideListenerActive = false
  }
}

watch(showPopover, (visible) => {
  if (visible) {
    attachPopoverGuards()
  } else {
    detachPopoverGuards()
  }
})

watch(query, () => {
  activeIndex.value = 0
})

watch(matches, (list) => {
  if (activeIndex.value >= list.length) {
    activeIndex.value = 0
  }
})

function closePopover() {
  open.value = false
}

function clearSearch() {
  query.value = ''
  open.value = false
  activeIndex.value = 0
}

function focusSearch() {
  open.value = true
  void nextTick(() => {
    inputRef.value?.focus()
    inputRef.value?.select()
  })
}

function onInput() {
  open.value = true
}

function onFocus() {
  if (query.value.trim().length > 0) {
    open.value = true
  }
}

function onFocusOut(e: FocusEvent) {
  const next = e.relatedTarget as Node | null
  if (next && rootRef.value?.contains(next)) return
  closePopover()
}

function scrollActiveIntoView() {
  void nextTick(() => {
    const el = listRef.value?.querySelector<HTMLElement>(`[data-search-index="${activeIndex.value}"]`)
    el?.scrollIntoView?.({ block: 'nearest' })
  })
}

function onKeydown(e: KeyboardEvent) {
  if (e.isComposing) return
  if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    if (query.value || open.value) {
      clearSearch()
    } else {
      inputRef.value?.blur()
    }
    return
  }
  if (!showPopover.value || matches.value.length === 0) return

  if (e.key === 'ArrowDown') {
    e.preventDefault()
    activeIndex.value = (activeIndex.value + 1) % matches.value.length
    scrollActiveIntoView()
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    activeIndex.value = (activeIndex.value - 1 + matches.value.length) % matches.value.length
    scrollActiveIntoView()
  } else if (e.key === 'Enter') {
    e.preventDefault()
    const picked = matches.value[activeIndex.value]
    if (picked) selectMatch(picked)
  }
}

function selectMatch(match: SettingSearchMatch) {
  emit('select', match)
  clearSearch()
  inputRef.value?.blur()
}

interface TextSegment {
  text: string
  hit: boolean
}

function highlightSegments(text: string): TextSegment[] {
  const tokens = query.value
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
  if (!text || tokens.length === 0) return [{ text, hit: false }]

  const lower = text.toLowerCase()
  const ranges: Array<[number, number]> = []
  for (const tok of tokens) {
    let from = 0
    while (from < lower.length) {
      const idx = lower.indexOf(tok, from)
      if (idx === -1) break
      ranges.push([idx, idx + tok.length])
      from = idx + tok.length
    }
  }
  if (ranges.length === 0) return [{ text, hit: false }]

  ranges.sort((a, b) => a[0] - b[0] || b[1] - a[1])
  const merged: Array<[number, number]> = []
  for (const r of ranges) {
    const last = merged[merged.length - 1]
    if (last && r[0] <= last[1]) {
      last[1] = Math.max(last[1], r[1])
    } else {
      merged.push([r[0], r[1]])
    }
  }

  const out: TextSegment[] = []
  let cursor = 0
  for (const [start, end] of merged) {
    if (start > cursor) out.push({ text: text.slice(cursor, start), hit: false })
    out.push({ text: text.slice(start, end), hit: true })
    cursor = end
  }
  if (cursor < text.length) out.push({ text: text.slice(cursor), hit: false })
  return out
}

function isOpen(): boolean {
  return showPopover.value
}

onUnmounted(() => {
  unregisterOverlay()
  detachPopoverGuards()
})

defineExpose({ focusSearch, clearSearch, isOpen })
</script>

<template>
  <div ref="rootRef" class="settings-search" @focusout="onFocusOut">
    <div class="input-clear-wrap">
      <input
        ref="inputRef"
        v-model="query"
        type="text"
        role="combobox"
        data-esc-local
        data-testid="settings-search-input"
        class="search-input settings-search-input"
        :placeholder="t('settings.search_placeholder')"
        :aria-label="t('settings.search_placeholder')"
        :title="`${t('settings.search_placeholder')} (Ctrl+F)`"
        :aria-expanded="showPopover"
        aria-controls="settings-search-listbox"
        :aria-activedescendant="showPopover && matches.length > 0 ? `settings-search-opt-${activeIndex}` : undefined"
        aria-autocomplete="list"
        @input="onInput"
        @focus="onFocus"
        @keydown="onKeydown"
      />
      <button
        v-if="query"
        type="button"
        class="input-clear-btn"
        data-testid="settings-search-clear"
        :title="t('input.clear')"
        @click="clearSearch"
      >
        ✕
      </button>
    </div>

    <div
      v-if="showPopover"
      id="settings-search-listbox"
      ref="listRef"
      class="settings-search-popover"
      role="listbox"
      data-testid="settings-search-popover"
    >
      <div v-if="matches.length === 0" class="settings-search-empty" data-testid="settings-search-empty">
        {{ t('settings.search_no_match') }}
      </div>
      <div
        v-for="(item, idx) in matches"
        :id="`settings-search-opt-${idx}`"
        :key="`${item.entry.tab}:${item.entry.key}`"
        role="option"
        :aria-selected="idx === activeIndex"
        :data-search-index="idx"
        :data-search-key="item.entry.key"
        class="settings-search-item"
        :class="{ active: idx === activeIndex }"
        @mouseenter="activeIndex = idx"
        @mousedown.prevent="selectMatch(item)"
      >
        <div class="settings-search-item-head">
          <span class="settings-search-item-label">
            <template v-for="(seg, si) in highlightSegments(item.label)" :key="si">
              <mark v-if="seg.hit" class="settings-search-mark">{{ seg.text }}</mark>
              <template v-else>{{ seg.text }}</template>
            </template>
          </span>
          <span class="settings-search-item-crumb">
            {{ item.sectionLabel && item.sectionLabel !== item.tabLabel ? `${item.tabLabel} › ${item.sectionLabel}` : item.tabLabel }}
          </span>
        </div>
        <div v-if="item.gateBlocked" class="settings-search-item-gate">
          {{ t('settings.search_requires_prefix', item.gateLabel) }}
        </div>
        <div v-else-if="item.desc" class="settings-search-item-desc">
          {{ item.desc }}
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.settings-search {
  position: relative;
  margin-bottom: 8px;
}

.settings-search-input {
  width: 100%;
  min-width: 0;
  padding: 6px 26px 6px 9px;
  font-size: var(--fs-meta);
}

.settings-search-popover {
  position: absolute;
  top: calc(100% + 4px);
  left: 0;
  width: 340px;
  max-width: min(360px, calc(100vw - 48px));
  max-height: 360px;
  overflow-y: auto;
  padding: 4px;
  background: var(--bg-panel);
  border: 1px solid var(--border-strong);
  border-radius: var(--radius);
  box-shadow: var(--shadow-card);
  z-index: var(--z-menu);
}

.settings-search-empty {
  padding: 12px 10px;
  font-size: var(--fs-meta);
  color: var(--text-muted);
  text-align: center;
}

.settings-search-item {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 7px 9px;
  border-radius: var(--radius-sm);
  cursor: pointer;
  transition: background var(--dur-hover) var(--ease-out);
}

.settings-search-item:hover,
.settings-search-item.active {
  background: var(--hover-surface);
}

.settings-search-item-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}

.settings-search-item-label {
  font-size: var(--fs-body);
  font-weight: 500;
  color: var(--text);
  min-width: 0;
}

.settings-search-item-crumb {
  font-size: var(--fs-caption);
  color: var(--text-muted);
  white-space: nowrap;
  flex-shrink: 0;
}

.settings-search-item-gate {
  font-size: var(--fs-caption);
  color: var(--warning-soft-text);
}

.settings-search-item-desc {
  font-size: var(--fs-caption);
  color: var(--text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.settings-search-mark {
  background: var(--primary-soft-bg);
  color: var(--primary-soft-text);
  border-radius: var(--radius-xs);
  padding: 0 2px;
}
</style>
