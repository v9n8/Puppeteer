import { backendErrorText } from '@/lib/backendError'
import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { startListsSync } from '@/lib/listsSync'
import { i18n } from '@/i18n'
import {
  MODEL_OPTIONS,
  claudeOptions as mergeClaude,
  codexOptions as mergeCodex,
  filterEnabledOptions,
  type SelectOption,
} from '@/lib/engineOptions'
import { intersectEnabled, parseEnabledModels, type EnabledModels } from '@/lib/enabledModels'
import { useAppSettingsStore } from './appSettings'
import { useProjectsStore } from './projects'

/**
 * Model catalog state, persisted by the backend in the `settings` table and
 * keyed by account. Screens hydrate it via `get_model_caches` — nothing is
 * discovered or probed on open, so launching the app / Run screen / composer
 * spawns no process.
 *
 * Both engines' lists are discovered by a manual scan and cached per account:
 *
 * - **Codex** has a real catalog (`codex debug models`); the fetched list
 *   REPLACES the curated fallback (keeping only the leading "Default").
 * - **Claude**'s scan reads the rows the CLI's `/model` picker offers
 *   (`supportedModels()`, no prompt sent); the pinned ids are MERGED with the
 *   curated table of `@/lib/engineOptions`, which keeps the `[1m]` rows.
 *
 * Separately, a Claude VALIDATION report records which ids the account still
 * serves — each check is a real one-word turn, run only on request.
 */
export interface FetchedModel {
  value: string
  label: string
  description?: string
  /** Reasoning effort levels the model takes (`codex debug models`). */
  effort_levels?: string[]
}

export interface ModelCacheEntry {
  account_key: string
  account_label: string
  source: string
  refreshed_at?: string | null
  models: FetchedModel[]
  error?: string | null
  error_at?: string | null
}

/** One model's verdict from the last validation sweep. */
export interface ModelValidation {
  model: string
  ok: boolean
  error?: string | null
}

export interface ModelValidationReport {
  account_key: string
  account_label: string
  checked_at: string
  results: ModelValidation[]
}

/** `claude_models_validate_progress` (commands/models.rs), while a sweep runs. */
export interface ModelValidationProgress {
  done: number
  total: number
  account_label: string
}

interface ModelCaches {
  codex: Record<string, ModelCacheEntry>
  codex_active_key: string
  claude?: Record<string, ModelCacheEntry>
  claude_active_key?: string
  claude_validation: Record<string, ModelValidationReport>
  claude_validation_active_key: string
}

function pickEntry<T>(map: Record<string, T>, activeKey: string): T | null {
  return map[activeKey] ?? map.default ?? Object.values(map)[0] ?? null
}

export const useModelCatalogStore = defineStore('modelCatalog', () => {
  const codexByAccount = ref<Record<string, ModelCacheEntry>>({})
  const codexActiveKey = ref('default')
  const codexLoading = ref(false)
  // Fatal (thrown) errors from the refresh command itself, distinct from a
  // discovery failure recorded on the cache entry.
  const codexThrow = ref<string | null>(null)

  const claudeByAccount = ref<Record<string, ModelCacheEntry>>({})
  const claudeActiveKey = ref('default')
  const claudeLoading = ref(false)
  const claudeThrow = ref<string | null>(null)

  const validationByAccount = ref<Record<string, ModelValidationReport>>({})
  const validationActiveKey = ref('default')
  const validating = ref(false)
  const validationThrow = ref<string | null>(null)
  const validationProgress = ref<ModelValidationProgress | null>(null)

  // Models that are on per engine (Settings › Model, V3-63), from the shared
  // settings; all on until they load. Every model picker filters through it.
  const appSettings = useAppSettingsStore()
  const enabled = computed(() => parseEnabledModels(appSettings.settings?.enabled_models))
  // A project may narrow it (Project › Model, V3-64): its pickers offer both lists' models.
  const projects = useProjectsStore()
  function enabledFor(projectId?: string | null): EnabledModels {
    const own = projectId ? projects.projects.find((p) => p.id === projectId)?.session_defaults?.enabled_models : null
    return intersectEnabled(enabled.value, own)
  }

  const loaded = ref(false)

  // One listener per window for the store's lifetime: a refresh or a check run in
  // another window (the Settings one) re-reads the caches here (lib/listsSync.ts).
  void startListsSync(listen, 'model_catalog', async () => {
    if (loaded.value) await ensureLoaded(true)
  })

  const codexEntry = computed(() => pickEntry(codexByAccount.value, codexActiveKey.value))
  const codexModels = computed<FetchedModel[]>(() => codexEntry.value?.models ?? [])
  function localizedError(error: string | null): string | null {
    return error === null ? null : backendErrorText(error, i18n.global.t)
  }

  const codexError = computed(() => localizedError(codexThrow.value ?? codexEntry.value?.error ?? null))
  const codexRefreshedAt = computed(() => codexEntry.value?.refreshed_at ?? null)
  const codexAccountLabel = computed(() => codexEntry.value?.account_label ?? '')

  const claudeEntry = computed(() => pickEntry(claudeByAccount.value, claudeActiveKey.value))
  const claudeModels = computed<FetchedModel[]>(() => claudeEntry.value?.models ?? [])
  const claudeError = computed(() => localizedError(claudeThrow.value ?? claudeEntry.value?.error ?? null))
  const claudeRefreshedAt = computed(() => claudeEntry.value?.refreshed_at ?? null)
  const claudeAccountLabel = computed(() => claudeEntry.value?.account_label ?? '')

  const validation = computed(() =>
    pickEntry(validationByAccount.value, validationActiveKey.value),
  )
  const validationCheckedAt = computed(() => validation.value?.checked_at ?? null)
  const validationAccountLabel = computed(() => validation.value?.account_label ?? '')
  const validationError = computed(() => localizedError(validationThrow.value))

  /** Verdict per model id, for O(1) lookup while rendering the selector. */
  const validationByModel = computed<Record<string, ModelValidation>>(() => {
    const out: Record<string, ModelValidation> = {}
    for (const r of validation.value?.results ?? []) out[r.model] = r
    return out
  })

  /** Models the last sweep could not reach. Empty when nothing has run yet. */
  const unsupportedModels = computed(() =>
    (validation.value?.results ?? []).filter((r) => !r.ok).map((r) => r.model),
  )

  /** Hydrate from the backend (no discovery, no probing). Loads once. */
  async function ensureLoaded(force = false) {
    appSettings.ensureLoaded().catch((e) => console.warn('[modelCatalog] settings load failed', e))
    if (loaded.value && !force) return
    // Throws when `get_model_caches` fails so Settings › Model can show its banner;
    // pickers call it with `.catch` and fall back to the curated lists.
    const caches = await invoke<ModelCaches>('get_model_caches')
    codexByAccount.value = caches.codex ?? {}
    codexActiveKey.value = caches.codex_active_key || 'default'
    claudeByAccount.value = caches.claude ?? {}
    claudeActiveKey.value = caches.claude_active_key || 'default'
    validationByAccount.value = caches.claude_validation ?? {}
    validationActiveKey.value = caches.claude_validation_active_key || 'default'
    loaded.value = true
  }

  /**
   * Check the given Claude ids against the signed-in account; the verdicts are
   * merged into the account's report (other ids keep theirs). Each check is a
   * real one-word turn — the only way to know whether `--model <id>` still
   * works — so this is strictly user-initiated.
   */
  async function validateClaude(models: string[]) {
    if (validating.value || !models.length) return
    validating.value = true
    validationThrow.value = null
    validationProgress.value = { done: 0, total: models.length, account_label: '' }
    const unlisten = await listen<ModelValidationProgress>('claude_models_validate_progress', (e) => {
      validationProgress.value = e.payload
    }).catch(() => null)
    try {
      const report = await invoke<ModelValidationReport>('validate_claude_models', { models })
      validationByAccount.value = {
        ...validationByAccount.value,
        [report.account_key]: report,
      }
      validationActiveKey.value = report.account_key
      loaded.value = true
    } catch (e) {
      validationThrow.value = String(e)
    } finally {
      unlisten?.()
      validationProgress.value = null
      validating.value = false
    }
  }

  /** Manually refresh Codex models via `codex debug models` and persist. */
  async function refreshCodex() {
    if (codexLoading.value) return
    codexLoading.value = true
    codexThrow.value = null
    try {
      const entry = await invoke<ModelCacheEntry>('refresh_codex_models')
      codexByAccount.value = { ...codexByAccount.value, [entry.account_key]: entry }
      codexActiveKey.value = entry.account_key
      loaded.value = true
    } catch (e) {
      codexThrow.value = String(e)
    } finally {
      codexLoading.value = false
    }
  }

  /** Read the Claude models the CLI offers (`supportedModels()`, no prompt sent) and persist. */
  async function discoverClaude() {
    if (claudeLoading.value) return
    claudeLoading.value = true
    claudeThrow.value = null
    try {
      const entry = await invoke<ModelCacheEntry>('discover_claude_models')
      claudeByAccount.value = { ...claudeByAccount.value, [entry.account_key]: entry }
      claudeActiveKey.value = entry.account_key
      loaded.value = true
    } catch (e) {
      claudeThrow.value = String(e)
    } finally {
      claudeLoading.value = false
    }
  }

  /** Delegates to the shared pure merge in `@/lib/engineOptions`. */
  function claudeOptions(base: SelectOption[]): SelectOption[] {
    return mergeClaude(base, claudeModels.value)
  }

  /** Delegates to the shared pure merge in `@/lib/engineOptions`. */
  function codexOptions(base: SelectOption[]): SelectOption[] {
    return mergeCodex(base, codexModels.value)
  }

  /**
   * Annotate a Claude option list with the last sweep's verdicts, so a model the
   * account no longer serves is visibly marked instead of failing at launch.
   * Options are never removed — a stale report must not hide a working model.
   */
  function withValidation(options: SelectOption[]): SelectOption[] {
    const verdicts = validationByModel.value
    if (!Object.keys(verdicts).length) return options
    return options.map((o) => {
      const v = verdicts[o.value]
      if (!v || v.ok) return o
      return {
        ...o,
        description: i18n.global.t('misc.modelOptions.notAvailable', {
          error: localizedError(v.error ?? null) ?? i18n.global.t('misc.modelOptions.checkFailed'),
        }),
      }
    })
  }

  /** `options` of `engine` without the models that are off (in Settings, or in
   * `projectId`'s own list); `current` (the select's value) stays, marked "turned
   * off" (lib/engineOptions). */
  function enabledOnly<T extends SelectOption>(engine: string, options: T[], current?: string | null, projectId?: string | null): T[] {
    return filterEnabledOptions(options, enabledFor(projectId), engine, current)
  }

  /** A picker's group of `engine`: the Claude list (scanned + curated) with the
   * last sweep's marks, or the scanned Codex list, without the models that are off. */
  function offered(engine: 'claude' | 'codex', current?: string | null, projectId?: string | null): SelectOption[] {
    const base = engine === 'codex' ? codexOptions(MODEL_OPTIONS.codex) : withValidation(claudeOptions(MODEL_OPTIONS.claude))
    return enabledOnly(engine, base, current, projectId)
  }

  return {
    // state
    codexByAccount,
    codexActiveKey,
    codexLoading,
    claudeByAccount,
    claudeActiveKey,
    claudeLoading,
    validating,
    validationProgress,
    loaded,
    // getters
    codexEntry,
    codexModels,
    codexError,
    codexRefreshedAt,
    codexAccountLabel,
    claudeEntry,
    claudeModels,
    claudeError,
    claudeRefreshedAt,
    claudeAccountLabel,
    validation,
    validationByModel,
    validationCheckedAt,
    validationAccountLabel,
    validationError,
    unsupportedModels,
    enabled,
    enabledFor,
    // actions
    ensureLoaded,
    validateClaude,
    refreshCodex,
    discoverClaude,
    claudeOptions,
    codexOptions,
    withValidation,
    enabledOnly,
    offered,
  }
})
