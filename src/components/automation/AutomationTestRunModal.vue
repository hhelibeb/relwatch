<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import BaseModal from '../ui/BaseModal.vue'
import AppIcon from '../ui/AppIcon.vue'
import {
  previewAutomationRule,
  type AutomationPreviewItem,
  type AutomationRule,
} from '../../api/automation'
import { t } from '../../i18n'
import { formatDate } from '../../utils'
import { extractErrorMessage } from '../../services/feedback'

const props = defineProps<{
  rule: AutomationRule
}>()

const emit = defineEmits<{
  close: []
  run: [releaseId: number]
}>()

const loading = ref(true)
const error = ref<string | null>(null)
const items = ref<AutomationPreviewItem[]>([])
const onlyMatched = ref(true)
const runningId = ref<number | null>(null)

const visibleItems = computed(() => {
  if (!onlyMatched.value) return items.value
  return items.value.filter((i) => i.matched)
})

async function loadCandidates() {
  loading.value = true
  error.value = null
  try {
    const res = await previewAutomationRule(
      {
        name: props.rule.name,
        enabled: props.rule.enabled,
        trigger_type: props.rule.trigger_type,
        conditions: props.rule.conditions,
        action_type: props.rule.action_type,
        action_config: props.rule.action_config,
        guards: props.rule.guards,
      },
      props.rule.id,
    )
    items.value = res.items
    if (res.matched_count === 0) {
      onlyMatched.value = false
    }
  } catch (e) {
    error.value = extractErrorMessage(e)
  } finally {
    loading.value = false
  }
}

function triggerRun(releaseId: number) {
  runningId.value = releaseId
  emit('run', releaseId)
}

onMounted(() => {
  void loadCandidates()
})
</script>

<template>
  <BaseModal
    modal-class="auto-test-modal"
    :aria-label="t('automation.test_modal_title', rule.name)"
    @close="emit('close')"
  >
    <div class="auto-test-header">
      <h3>{{ t('automation.test_modal_title', rule.name) }}</h3>
      <button type="button" class="auto-test-close" @click="emit('close')">
        <AppIcon name="close-icon" :size="14" />
      </button>
    </div>

    <div class="auto-test-body">
      <p class="auto-test-desc">{{ t('automation.test_modal_desc') }}</p>

      <label class="auto-test-filter">
        <input v-model="onlyMatched" type="checkbox" />
        <span>{{ t('automation.test_only_matched') }}</span>
      </label>

      <div v-if="loading" class="auto-test-empty">{{ t('automation.preview_loading') }}</div>
      <div v-else-if="error" class="auto-test-error">{{ error }}</div>
      <div v-else-if="visibleItems.length === 0" class="auto-test-empty">
        {{ t('automation.preview_empty') }}
      </div>
      <ul v-else class="auto-test-list">
        <li v-for="item in visibleItems" :key="item.release_id" class="auto-test-item">
          <div class="auto-test-item-main">
            <div class="auto-test-item-top">
              <span class="auto-test-src">{{ item.source_name }}</span>
              <span v-if="item.matched" class="auto-test-match-tag">{{ t('automation.preview_matched') }}</span>
              <span class="auto-test-time">{{ formatDate(item.published_at) }}</span>
            </div>
            <div class="auto-test-title" :title="item.release_name">{{ item.release_name }}</div>
          </div>
          <button
            type="button"
            class="btn-primary auto-test-run-btn"
            :disabled="runningId !== null"
            @click="triggerRun(item.release_id)"
          >
            {{ t('automation.test_run_now') }}
          </button>
        </li>
      </ul>
    </div>
  </BaseModal>
</template>

<style scoped>
:global(.auto-test-modal) {
  width: min(560px, 100%);
  max-height: calc(100vh - 48px);
}

.auto-test-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-shrink: 0;
  padding: 12px 16px;
  border-bottom: 1px solid var(--border);
}

.auto-test-header h3 {
  margin: 0;
  font-size: var(--fs-title);
}

.auto-test-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  background: transparent;
  border: none;
  border-radius: var(--radius-sm);
  color: var(--text-muted);
  cursor: pointer;
  padding: 0;
}

.auto-test-close:hover {
  background: var(--hover-surface);
  color: var(--text);
}

.auto-test-body {
  flex: 1;
  min-height: 0;
  padding: 14px 16px 16px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.auto-test-desc {
  margin: 0;
  font-size: var(--fs-meta);
  color: var(--text-muted);
}

.auto-test-filter {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-size: var(--fs-meta);
  cursor: pointer;
}

.auto-test-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.auto-test-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 9px 11px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--bg-subtle);
}

.auto-test-item-main {
  min-width: 0;
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.auto-test-item-top {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--fs-caption);
  color: var(--text-muted);
}

.auto-test-match-tag {
  padding: 1px 6px;
  border-radius: var(--radius-xs);
  background: var(--success-soft-bg);
  color: var(--success-soft-text);
}

.auto-test-title {
  font-size: var(--fs-body);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.auto-test-run-btn {
  flex-shrink: 0;
  padding: 5px 12px;
  font-size: var(--fs-meta);
}

.auto-test-empty {
  padding: 20px 0;
  text-align: center;
  color: var(--text-muted);
  font-size: var(--fs-meta);
}

.auto-test-error {
  color: var(--danger);
  font-size: var(--fs-meta);
}
</style>
