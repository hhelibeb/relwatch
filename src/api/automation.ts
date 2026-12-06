import { invokeI18nFn } from './client'
import { commands } from '../bindings'
import type {
  AutomationGuards,
  AutomationPreviewResult,
  AutomationRule,
  AutomationRuleInput,
  AutomationRunFilter,
  AutomationRunsPage,
  AutomationSettings,
  AutomationTestRunResult,
} from '../bindings'

export type {
  AutomationConditions,
  AutomationGuards,
  AutomationPreviewItem,
  AutomationPreviewResult,
  AutomationRule,
  AutomationRuleInput,
  AutomationRun,
  AutomationRunFilter,
  AutomationRunsPage,
  AutomationRunSummary,
  AutomationSettings,
  AutomationTestRunResult,
  RunAgentActionConfig,
} from '../bindings'

export const TRIGGER_RELEASE_DETECTED = 'release.detected'
export const ACTION_RUN_AGENT = 'run_agent'
export const SESSION_STRATEGY_PER_TRIGGER = 'per_trigger'

export const AUTOMATION_MAX_AGE_HOURS_LIMIT = 8760
export const AUTOMATION_MAX_COOLDOWN_MINUTES_LIMIT = 10080
export const AUTOMATION_MAX_RUNS_PER_DAY_LIMIT = 1000

export function defaultAutomationSettings(): AutomationSettings {
  return {
    enabled: true,
    paused: false,
    default_skip_initial_sync: true,
    default_only_latest_per_poll: true,
    default_max_age_hours: 72,
    default_cooldown_minutes: 0,
    default_max_runs_per_day: 10,
  }
}

export function defaultGuardsFromSettings(s?: AutomationSettings | null): AutomationGuards {
  return {
    skip_initial_sync: s?.default_skip_initial_sync ?? true,
    only_latest_per_poll: s?.default_only_latest_per_poll ?? true,
    max_age_hours: s?.default_max_age_hours ?? 72,
    cooldown_minutes: s?.default_cooldown_minutes ?? 0,
    max_runs_per_day: s?.default_max_runs_per_day ?? 10,
  }
}

export async function getAutomationSettings(): Promise<AutomationSettings> {
  return invokeI18nFn(commands.getAutomationSettings)
}

export async function saveAutomationSettings(
  settings: AutomationSettings,
): Promise<AutomationSettings> {
  return invokeI18nFn(() => commands.saveAutomationSettings(settings))
}

export async function setAutomationPaused(paused: boolean): Promise<void> {
  await invokeI18nFn(() => commands.setAutomationPaused(paused))
}

export async function listAutomationRules(): Promise<AutomationRule[]> {
  return invokeI18nFn(commands.listAutomationRules)
}

export async function createAutomationRule(input: AutomationRuleInput): Promise<AutomationRule> {
  return invokeI18nFn(() => commands.createAutomationRule(input))
}

export async function updateAutomationRule(
  id: number,
  input: AutomationRuleInput,
): Promise<AutomationRule> {
  return invokeI18nFn(() => commands.updateAutomationRule(id, input))
}

export async function setAutomationRuleEnabled(id: number, enabled: boolean): Promise<void> {
  await invokeI18nFn(() => commands.setAutomationRuleEnabled(id, enabled))
}

export async function deleteAutomationRule(id: number): Promise<void> {
  await invokeI18nFn(() => commands.deleteAutomationRule(id))
}

export async function listAutomationRuns(
  filter: AutomationRunFilter = { rule_id: null, status: null, limit: 50, offset: 0 },
): Promise<AutomationRunsPage> {
  return invokeI18nFn(() => commands.listAutomationRuns(filter))
}

export async function previewAutomationRule(
  input: AutomationRuleInput,
  ruleId: number | null = null,
): Promise<AutomationPreviewResult> {
  return invokeI18nFn(() => commands.previewAutomationRule(input, ruleId))
}

export async function testRunAutomationRule(
  ruleId: number,
  releaseId: number,
): Promise<AutomationTestRunResult> {
  return invokeI18nFn(() => commands.testRunAutomationRule(ruleId, releaseId))
}
