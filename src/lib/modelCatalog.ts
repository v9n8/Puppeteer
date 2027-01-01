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
  /** Claude alias → the id this scan says it runs (`opus` → `claude-opus-5-5`); absent when none. */
  aliases?: Record<string, string>
}

export interface CatalogState {
  byAccount: Record<CatalogEngine, Record<string, ModelCacheEntry>>
  activeKey: Record<CatalogEngine, string>
  /** Keep-on-save only (otherScannedIds): the last scan's ids of each managed account with no
   * verified list now (signed out, scan pending). Never offered. */
  known?: Record<CatalogEngine, Record<string, string[]>>
}

/** The `get_model_caches` answer. */
export interface ModelCaches {
  codex: Record<string, ModelCacheEntry>
  codex_active_key: string
  claude?: Record<string, ModelCacheEntry>
  claude_active_key?: string
  /** Account id → its last scan's ids (see `CatalogState.known`); absent from older hosts and mocks. */
  claude_known?: Record<string, string[]> | null
  codex_known?: Record<string, string[]> | null
}

/** The store's state for a `get_model_caches` answer; a missing part reads as empty. */
export function catalogStateOf(caches: ModelCaches): CatalogState {
  return {
    byAccount: { claude: caches.claude ?? {}, codex: caches.codex ?? {} },
    activeKey: { claude: caches.claude_active_key || 'default', codex: caches.codex_active_key || 'default' },
    known: { claude: caches.claude_known ?? {}, codex: caches.codex_known ?? {} },
  }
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

/** A source's completed scan; none while no scan of it has completed. */
export function verifiedRows(state: CatalogState, engine: CatalogEngine, key: string | null): FetchedModel[] {
  const entry = key ? state.byAccount[engine][key] : undefined
  return entry?.refreshed_at ? entry.models : []
}

/** The ids other verified scans of `engine` list that `shown` leaves out, then the ids of
 * the last scan of each account that has no verified list now (`known`), once each, in
 * store order. A list saved from one account's view keeps them as saved, so a model only
 * another account offers is not turned off by a save made elsewhere. */
export function otherScannedIds(state: CatalogState, engine: CatalogEngine, shown: readonly string[]): string[] {
  const out: string[] = []
  const add = (value: string) => {
    if (!shown.includes(value) && !out.includes(value)) out.push(value)
  }
  for (const key of Object.keys(state.byAccount[engine])) {
    // Same rule as sourceKey: the cached native Codex scan is never a source.
    if (engine === 'codex' && key === NATIVE_SOURCE) continue
    for (const { value } of discoveredOptions(verifiedRows(state, engine, key))) add(value)
  }
  // Accounts without a verified list now (signed out, scan pending): their last scan's ids, same rules as a scan.
  for (const [key, ids] of Object.entries(state.known?.[engine] ?? {})) {
    // The native profile has no managed identity, so the host never records it.
    if (key === NATIVE_SOURCE) continue
    for (const { value } of discoveredOptions(ids.map((value) => ({ value, label: value })))) add(value)
  }
  return out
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

/** The first of `choices` that is eligible, else the first eligible ID, else null. A
 * saved Claude alias counts as the id the source's scan maps it to (`aliases`), as the
 * host's default order does. */
export function pickDefault(
  ids: readonly string[],
  choices: readonly (string | null | undefined)[],
  aliases: Readonly<Record<string, string>> = {},
): string | null {
  for (const choice of choices) {
    const saved = choice?.trim()
    const id = saved && Object.prototype.hasOwnProperty.call(aliases, saved) ? aliases[saved] : saved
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

/** The fields of a managed account Settings › Model reads. */
export interface CatalogAccount {
  id: string
  label: string
  status: string
  is_default: boolean
}

export interface SettingsSource {
  /** Whose list the page shows; null = none. */
  key: string | null
  /** `key` is another ready account's, shown because the default needs a sign-in. */
  fallback: boolean
  /** The engine's default managed account when it is not ready. */
  needsLogin: CatalogAccount | null
  /** The ready account offered as the new default (the shown one first); null when none is ready. */
  other: CatalogAccount | null
  /** The account a scan, the status and the scan error name; undefined = the catalog's active source. */
  scanAccount: string | undefined
  /** Whether Scan can reach a source while the page shows none. */
  scannable: boolean
}

/**
 * The source Settings › Model manages. Pickers and runs keep the default's source,
 * so a default that needs a sign-in leaves them empty; this page alone shows the
 * first ready account's list instead (store order), so the engine-wide on/off list
 * stays editable, and it names the default so the user picks the fix: no account
 * is switched here. `accounts` is the engine's managed account list.
 */
export function pickSettingsSource(
  state: CatalogState,
  engine: CatalogEngine,
  accounts: readonly CatalogAccount[],
): SettingsSource {
  const byKey = state.byAccount[engine]
  const active = state.activeKey[engine]
  const def = accounts.find((a) => a.is_default) ?? null
  const needsLogin = def && def.status !== 'ready' ? def : null
  const readyDefault = def && !needsLogin ? def.id : null
  // The account list can be newer than the catalog (the default just changed): the
  // ready default's own entry counts as the active one until the catalog catches up.
  const own = byKey[active] ? active : readyDefault && byKey[readyDefault] ? readyDefault : null
  const ready = accounts.filter((a) => a.status === 'ready' && a.id !== def?.id)
  const listed = !own && needsLogin ? ready.find((a) => byKey[a.id]) ?? null : null
  const key = own ?? listed?.id ?? null
  // A ready default without an entry yet (just added) is still what a scan reaches.
  const target = key ?? readyDefault
  return {
    key,
    fallback: listed !== null,
    needsLogin,
    other: needsLogin ? listed ?? ready[0] ?? null : null,
    scanAccount: target && target !== active ? target : undefined,
    // The native Claude profile is reachable while no account is managed: a scan re-checks its sign-in.
    scannable: target !== null || (engine === 'claude' && active === NATIVE_SOURCE && !def),
  }
}

/** A saved value the select cannot show as an option (not in the discovered
 * list), so the select can name it instead of a blank placeholder. '' and
 * listed values give null. */
export function unlistedValue(value: string | null | undefined, options: readonly { value: string }[]): string | null {
  const saved = value?.trim()
  return saved && !options.some((o) => o.value === saved) ? saved : null
}
