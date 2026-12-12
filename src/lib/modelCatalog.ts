// Which models a picker may offer, from the host's verified model catalog
// (`get_model_caches`). A list belongs to one source: a managed account, or the
// native Claude CLI profile (key `default`) when a run would reach it. A source without
// a completed scan offers nothing: no curated table, no saved ID and no other
// account's list stands in. Pure: the store wraps it and `node --test` loads it.
import { discoveredOptions, type FetchedModel, type SelectOption } from './engineOptions.ts'
import { isModelOff, type EnabledModels } from './enabledModels.ts'

export type CatalogEngine = 'claude' | 'codex'
export const CATALOG_ENGINES: readonly CatalogEngine[] = ['claude', 'codex']
/** The cache key of the native CLI profile. */
export const NATIVE_SOURCE = 'default'

export interface ModelCacheEntry {
  account_key: string
  account_label: string
  source: string
  refreshed_at?: string | null
  models: FetchedModel[]
  error?: string | null
  error_at?: string | null
  /** Changes when the source is removed and added again; a late result of the old one is dropped. */
  lifetime?: string
  /** The engine's own default, when the scan reported one. */
  reported_default?: string | null
  /** Set while a scan of this lifetime is running. */
  scanning?: string | null
  /** The last sign-in check failed without saying "signed out"; the list is the last verified one. */
  check_error?: string | null
}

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

export interface CatalogState {
  byAccount: Record<CatalogEngine, Record<string, ModelCacheEntry>>
  activeKey: Record<CatalogEngine, string>
  validation: Record<string, ModelValidationReport>
}

/**
 * The cache key a picker reads. `accountId` undefined: the project's linked
 * account, else the app's active source. A string: exactly that account. `null`:
 * the native Claude profile, only while a run would reach it (no project account and no
 * default managed account). `null` result: no source.
 */
export function sourceKey(
  state: CatalogState,
  engine: CatalogEngine,
  projectAccount: string | null | undefined,
  accountId?: string | null,
): string | null {
  const active = state.activeKey[engine]
  if (accountId === null) return engine === 'claude' && !projectAccount && active === NATIVE_SOURCE ? NATIVE_SOURCE : null
  const key = accountId ?? (projectAccount || active)
  return engine === 'codex' && key === NATIVE_SOURCE ? null : key || null
}

/** A source's completed scan without the models its own check found unusable. */
export function verifiedRows(state: CatalogState, engine: CatalogEngine, key: string | null): FetchedModel[] {
  const entry = key ? state.byAccount[engine][key] : undefined
  if (!entry?.refreshed_at) return []
  const report = engine === 'claude' && key ? state.validation[key] : undefined
  const failed = new Set((report?.results ?? []).filter((r) => !r.ok).map((r) => r.model))
  return entry.models.filter((m) => !failed.has(m.value))
}

/** The concrete models a picker offers: verified, in engine order, without the ones turned off. */
export function eligibleOptions(
  state: CatalogState,
  engine: CatalogEngine,
  key: string | null,
  enabled: EnabledModels | null,
): SelectOption[] {
  return discoveredOptions(verifiedRows(state, engine, key)).filter((o) => !isModelOff(engine, o.value, enabled))
}

/** The first of `choices` that is eligible, else the first eligible ID, else null. */
export function pickDefault(ids: readonly string[], choices: readonly (string | null | undefined)[]): string | null {
  for (const choice of choices) {
    const id = choice?.trim()
    if (id && ids.includes(id)) return id
  }
  return ids[0] ?? null
}

export type SourceStatus = 'loading' | 'none' | 'scanning' | 'failed' | 'empty' | 'ready'

/** What a picker shows next to an empty or partial list. */
export function sourceStatus(state: CatalogState, engine: CatalogEngine, key: string | null, loaded: boolean): SourceStatus {
  if (!loaded) return 'loading'
  const entry = key ? state.byAccount[engine][key] : undefined
  if (!entry) return 'none'
  if (entry.scanning) return 'scanning'
  if (!entry.refreshed_at) return entry.error ? 'failed' : 'scanning'
  return verifiedRows(state, engine, key).length ? 'ready' : 'empty'
}

/** A saved value the select cannot show as an option (not in the discovered
 * list), so the select can name it instead of a blank placeholder. '' and
 * listed values give null. */
export function unlistedValue(value: string | null | undefined, options: readonly { value: string }[]): string | null {
  const saved = value?.trim()
  return saved && !options.some((o) => o.value === saved) ? saved : null
}
