import { backendErrorText } from '@/lib/backendError'
import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { startListsSync } from '@/lib/listsSync'
import { startAccountsSync } from '@/lib/accountsSync'
import { i18n } from '@/i18n'
import { filterEnabledOptions, type FetchedModel, type SelectOption } from '@/lib/engineOptions'
import { intersectEnabled, parseEnabledModels, type EnabledModels } from '@/lib/enabledModels'
import {
  CATALOG_ENGINES,
  NATIVE_SOURCE,
  eligibleOptions,
  pickDefault,
  sourceKey,
  sourceStatus,
  type CatalogEngine,
  type CatalogState,
  type ModelCacheEntry,
  type ModelValidation,
  type ModelValidationReport,
  type SourceStatus,
} from '@/lib/modelCatalog'
import { useAppSettingsStore } from './appSettings'
import { useProjectsStore } from './projects'

export type { FetchedModel } from '@/lib/engineOptions'
export type { ModelCacheEntry, ModelValidation, ModelValidationReport } from '@/lib/modelCatalog'

/**
 * The host's verified model catalog (`commands/models`). The host scans each
 * usable source (a signed-in managed account, or the native CLI profile when a
 * run would use it) once per source lifetime and drops stale results; this store
 * reads the result and asks the host to reconcile:
 *
 * - at the first load of each window, on an account change and on window focus
 *   (`get_model_caches` with `reconcile: true`; the host coalesces them);
 * - on `lists:changed` it only re-reads (`reconcile: false`), so an empty or
 *   failed scan never triggers another one.
 *
 * Executable changes reconcile on the host (`update_setting`). Defaults the host
 * repairs arrive through `settings:changed`, which an open Settings form follows.
 * A Claude VALIDATION report (a real one-word turn per id, only on request)
 * hides the ids the account cannot run.
 */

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

/** Focus reconciles run CLI status checks: at most one per this interval. */
const FOCUS_RECONCILE_MS = 60_000

export const useModelCatalogStore = defineStore('modelCatalog', () => {
  const state = ref<CatalogState>({
    byAccount: { claude: {}, codex: {} },
    activeKey: { claude: 'default', codex: 'default' },
    validation: {},
  })
  const loaded = ref(false)
  const loadError = ref<string | null>(null)
  // Manual scans in progress, and errors thrown by the scan command itself (a
  // scan's own failure is on its entry).
  const codexLoading = ref(false)
  const codexThrow = ref<string | null>(null)
  const claudeLoading = ref(false)
  const claudeThrow = ref<string | null>(null)

  const validating = ref(false)
  const validationThrow = ref<string | null>(null)
  const validationProgress = ref<ModelValidationProgress | null>(null)

  const appSettings = useAppSettingsStore()
  const enabled = computed(() => parseEnabledModels(appSettings.settings?.enabled_models))
  const projects = useProjectsStore()
  const projectOf = (projectId?: string | null) => (projectId ? projects.projects.find((p) => p.id === projectId) : undefined)
  /** Settings › Model narrowed by the project's own list (Project › Model). */
  function enabledFor(projectId?: string | null): EnabledModels {
    return intersectEnabled(enabled.value, projectOf(projectId)?.session_defaults?.enabled_models)
  }

  // Reads may answer out of order: only the newest started one is applied.
  let generation = 0
  async function load(reconcile: boolean) {
    const mine = ++generation
    const caches = await invoke<ModelCaches>('get_model_caches', { reconcile })
    if (mine !== generation) return
    state.value = {
      byAccount: { claude: caches.claude ?? {}, codex: caches.codex ?? {} },
      activeKey: { claude: caches.claude_active_key || 'default', codex: caches.codex_active_key || 'default' },
      validation: caches.claude_validation ?? {},
    }
    loaded.value = true
    loadError.value = null
  }

  let syncing = false
  let lastFocusReconcile = 0
  function reconcile() {
    return load(true).catch((e) => {
      loadError.value = String(e)
      console.warn('[modelCatalog] reconcile failed', e)
    })
  }
  function startSync() {
    if (syncing) return
    syncing = true
    void startListsSync(listen, 'model_catalog', () => load(false))
    void startAccountsSync(listen, 'claude', reconcile)
    void startAccountsSync(listen, 'codex', reconcile)
    if (typeof window !== 'undefined') {
      window.addEventListener('focus', () => {
        const now = Date.now()
        if (now - lastFocusReconcile < FOCUS_RECONCILE_MS) return
        lastFocusReconcile = now
        void reconcile()
      })
    }
  }

  /** First call per window reconciles; later calls only re-read when `force`. Throws on a read failure. */
  async function ensureLoaded(force = false) {
    appSettings.ensureLoaded().catch((e) => console.warn('[modelCatalog] settings load failed', e))
    const first = !syncing
    startSync()
    if (first) {
      lastFocusReconcile = Date.now()
      return load(true)
    }
    if (force || !loaded.value) return load(false)
  }

  function localizedError(error: string | null): string | null {
    return error === null ? null : backendErrorText(error, i18n.global.t)
  }

  const entryOf = (engine: CatalogEngine, key: string | null) => (key ? state.value.byAccount[engine][key] ?? null : null)
  const activeEntry = (engine: CatalogEngine) => entryOf(engine, state.value.activeKey[engine])

  // The app's active source of each engine, as Settings › Model manages it.
  const codexEntry = computed(() => activeEntry('codex'))
  const codexModels = computed<FetchedModel[]>(() => (codexEntry.value?.refreshed_at ? codexEntry.value.models : []))
  const codexError = computed(() => localizedError(codexThrow.value ?? codexEntry.value?.error ?? null))
  const codexRefreshedAt = computed(() => codexEntry.value?.refreshed_at ?? null)
  const codexAccountLabel = computed(() => codexEntry.value?.account_label ?? '')
  const claudeEntry = computed(() => activeEntry('claude'))
  const claudeModels = computed<FetchedModel[]>(() => (claudeEntry.value?.refreshed_at ? claudeEntry.value.models : []))
  const claudeError = computed(() => localizedError(claudeThrow.value ?? claudeEntry.value?.error ?? null))
  const claudeRefreshedAt = computed(() => claudeEntry.value?.refreshed_at ?? null)
  const claudeAccountLabel = computed(() => claudeEntry.value?.account_label ?? '')

  const validation = computed(() => state.value.validation[state.value.activeKey.claude] ?? null)
  const validationCheckedAt = computed(() => validation.value?.checked_at ?? null)
  const validationAccountLabel = computed(() => validation.value?.account_label ?? '')
  const validationError = computed(() => localizedError(validationThrow.value))
  /** Verdict per model id of the active Claude source. */
  const validationByModel = computed<Record<string, ModelValidation>>(() => {
    const out: Record<string, ModelValidation> = {}
    for (const r of validation.value?.results ?? []) out[r.model] = r
    return out
  })
  const unsupportedModels = computed(() => (validation.value?.results ?? []).filter((r) => !r.ok).map((r) => r.model))

  /** The source a picker of `engine` reads (see `sourceKey` for `accountId`). */
  function keyFor(engine: CatalogEngine, projectId?: string | null, accountId?: string | null) {
    const project = projectOf(projectId)
    const projectAccount = engine === 'codex' ? project?.codex_account_id : project?.claude_account_id
    return sourceKey(state.value, engine, projectAccount, accountId)
  }

  /** The eligible concrete models of `engine` for the applicable source. `current`
   * is accepted for compatibility only: a saved ID is never evidence of discovery. */
  function offered(
    engine: CatalogEngine,
    _current?: string | null,
    projectId?: string | null,
    accountId?: string | null,
  ): SelectOption[] {
    return eligibleOptions(state.value, engine, keyFor(engine, projectId, accountId), enabledFor(projectId))
  }

  /** Engines with at least one eligible model for the project (or the app). */
  function availableEngines(projectId?: string | null): CatalogEngine[] {
    return CATALOG_ENGINES.filter((engine) => offered(engine, null, projectId).length > 0)
  }

  function resolveModel(engine: CatalogEngine, projectId: string | null | undefined, accountId: string | null | undefined, withOverride: boolean) {
    const ids = offered(engine, null, projectId, accountId).map((o) => o.value)
    const project = withOverride ? projectOf(projectId)?.session_defaults : undefined
    const settings = appSettings.settings
    return pickDefault(ids, [
      engine === 'codex' ? project?.model_codex : project?.model_claude,
      engine === 'codex' ? settings?.codex_model : settings?.claude_model,
      entryOf(engine, keyFor(engine, projectId, accountId))?.reported_default,
    ])
  }

  /** Project override, app model, reported default, then the first eligible model; null when none. */
  function defaultModel(engine: CatalogEngine, projectId?: string | null, accountId?: string | null): string | null {
    return resolveModel(engine, projectId, accountId, true)
  }

  /** What a project without its own override inherits: `defaultModel` minus the override. */
  function inheritedModel(engine: CatalogEngine, projectId?: string | null): string | null {
    return resolveModel(engine, projectId, undefined, false)
  }

  /** The latest scan error of the applicable source, localized; null when it last succeeded. */
  function sourceError(engine: CatalogEngine, projectId?: string | null, accountId?: string | null): string | null {
    const key = keyFor(engine, projectId, accountId)
    const thrown = key === state.value.activeKey[engine] ? (engine === 'codex' ? codexThrow : claudeThrow).value : null
    return localizedError(thrown ?? entryOf(engine, key)?.error ?? null)
  }

  /** Why the applicable source's sign-in could not be confirmed (its list is the last verified one); null when it was. */
  function checkError(engine: CatalogEngine, projectId?: string | null, accountId?: string | null): string | null {
    return localizedError(entryOf(engine, keyFor(engine, projectId, accountId))?.check_error ?? null)
  }

  /** The account a manual scan of the applicable source names (null = native). */
  function sourceAccount(engine: CatalogEngine, projectId?: string | null, accountId?: string | null): string | null {
    const key = keyFor(engine, projectId, accountId)
    return key && key !== NATIVE_SOURCE ? key : null
  }

  /** Loading / no source / scanning / failed / empty / ready, for a picker's hint. */
  function status(engine: CatalogEngine, projectId?: string | null, accountId?: string | null): SourceStatus {
    if ((engine === 'codex' ? codexLoading : claudeLoading).value) return 'scanning'
    return sourceStatus(state.value, engine, keyFor(engine, projectId, accountId), loaded.value)
  }

  /** `options` of `engine` without the models that are off (in Settings, or in `projectId`'s own list). */
  function enabledOnly<T extends SelectOption>(engine: string, options: T[], current?: string | null, projectId?: string | null): T[] {
    return filterEnabledOptions(options, enabledFor(projectId), engine, current)
  }

  /**
   * Check the given Claude ids against the active account; the verdicts are
   * merged into the account's report. Each check is a real one-word turn, so this
   * is strictly user-initiated.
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
      await invoke<ModelValidationReport>('validate_claude_models', { models })
      await load(false)
    } catch (e) {
      validationThrow.value = String(e)
    } finally {
      unlisten?.()
      validationProgress.value = null
      validating.value = false
    }
  }

  /** Scan one source again (the app's active one unless `accountId` is given). */
  async function rescan(engine: CatalogEngine, accountId?: string | null) {
    const busy = engine === 'codex' ? codexLoading : claudeLoading
    const thrown = engine === 'codex' ? codexThrow : claudeThrow
    if (busy.value) return
    busy.value = true
    thrown.value = null
    try {
      const command = engine === 'codex' ? 'refresh_codex_models' : 'discover_claude_models'
      await invoke<ModelCacheEntry>(command, { accountId: accountId ?? null })
    } catch (e) {
      thrown.value = String(e)
    } finally {
      busy.value = false
    }
    await load(false).catch((e) => console.warn('[modelCatalog] read after scan failed', e))
  }
  const refreshCodex = (accountId?: string | null) => rescan('codex', accountId)
  const discoverClaude = (accountId?: string | null) => rescan('claude', accountId)

  return {
    // state
    state,
    loaded,
    loadError,
    codexLoading,
    claudeLoading,
    validating,
    validationProgress,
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
    reconcile,
    validateClaude,
    rescan,
    refreshCodex,
    discoverClaude,
    enabledOnly,
    offered,
    availableEngines,
    defaultModel,
    inheritedModel,
    status,
    sourceError,
    sourceAccount,
    checkError,
  }
})
