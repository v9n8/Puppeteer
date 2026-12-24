/**
 * The Controller composer's engine / model / account, from the Host's verified
 * catalog (`model_sources`, `project_defaults`, `default_engine`), with the same
 * rules as the desktop session menu (lib/sessionSelection): a draft follows its
 * project, else the app; only engines with eligible models of the session's
 * account are offered; a started session keeps its engine; an account is
 * offered only when it can run the chosen model. Pure, so `node --test` covers it.
 */
import { discoveredOptions, type CombinedOption } from '../lib/engineOptions.ts'
import { isModelOff, type EnabledModels } from '../lib/enabledModels.ts'
import { markDefault } from '../lib/defaultMark.ts'
import { pickValue } from '../lib/sessionSelection.ts'
import type { ModelSource, ProjectDefaults } from './modelSources.ts'
import type { ClaudeAccountChoice } from './protocol.ts'

export type PickerEngine = 'claude' | 'codex'
const ENGINES: readonly PickerEngine[] = ['claude', 'codex']

export interface PickerCatalog {
  sources: readonly ModelSource[]
  projectDefaults: Record<string, ProjectDefaults>
  defaultEngine: string
  accounts: Record<PickerEngine, readonly ClaudeAccountChoice[]>
  /** Models on for this session's project (Settings › Model narrowed by Project › Model). */
  enabled: EnabledModels | null
}

export interface PickerSession {
  projectId: string | null
  /** The engine of a session that started; null for a draft. */
  lockedEngine: PickerEngine | null
  /** The run's own account pick per engine ('' = none). */
  accountPicks: Record<PickerEngine, string>
  /** The engine and model picked for this session ('' = none). */
  engine: string
  model: string
}

export interface PickerSelection {
  engine: PickerEngine
  model: string
  /** null: the Host's native CLI profile. */
  accountId: string | null
}

const asEngine = (v: string | null | undefined): PickerEngine | null => (v === 'claude' || v === 'codex' ? v : null)

/** The account a turn of `engine` uses: the run's pick, else the project's, else the default one. */
export function accountOf(engine: PickerEngine, session: PickerSession, catalog: PickerCatalog): string | null {
  const project = session.projectId ? catalog.projectDefaults[session.projectId] : undefined
  return session.accountPicks[engine]
    || project?.[`${engine}_account_id`]
    || catalog.accounts[engine].find((a) => a.is_default)?.id
    || null
}

/** The catalog source a session of `engine` on `account` reads; Codex without an account has none. */
export function sourceOf(engine: PickerEngine, account: string | null, catalog: PickerCatalog): ModelSource | undefined {
  if (engine === 'codex' && !account) return undefined
  return catalog.sources.find((s) => s.engine === engine && s.account_id === account)
}

function eligibleOptions(engine: PickerEngine, account: string | null, catalog: PickerCatalog) {
  return discoveredOptions(sourceOf(engine, account, catalog)?.models ?? []).filter((o) => !isModelOff(engine, o.value, catalog.enabled))
}

/** The eligible model IDs of `engine` on `account`, in engine order. */
export function eligibleIds(engine: PickerEngine, account: string | null, catalog: PickerCatalog): string[] {
  return eligibleOptions(engine, account, catalog).map((o) => o.value)
}

/** What a session of `engine` runs without a pick: project override → the Host's default → first eligible. */
export function defaultModelOf(engine: PickerEngine, session: PickerSession, catalog: PickerCatalog): string | null {
  const account = accountOf(engine, session, catalog)
  const ids = eligibleIds(engine, account, catalog)
  const project = session.projectId ? catalog.projectDefaults[session.projectId] : undefined
  return [project?.[`model_${engine}`], sourceOf(engine, account, catalog)?.default_model].find((m) => !!m && ids.includes(m))
    ?? ids[0] ?? null
}

/** The engine, model and account the composer shows and sends; null while the catalog offers nothing. */
export function resolveSelection(session: PickerSession, catalog: PickerCatalog): PickerSelection | null {
  const project = session.projectId ? catalog.projectDefaults[session.projectId] : undefined
  const preferred = session.lockedEngine ?? asEngine(session.engine) ?? asEngine(project?.engine) ?? asEngine(catalog.defaultEngine) ?? 'claude'
  let engine = preferred
  // A draft without a pick moves to the engine that has models when its default has none.
  if (!session.lockedEngine && !asEngine(session.engine) && !defaultModelOf(engine, session, catalog)) {
    engine = ENGINES.find((e) => defaultModelOf(e, session, catalog)) ?? engine
  }
  const picked = asEngine(session.engine) === engine ? session.model : ''
  const model = picked || defaultModelOf(engine, session, catalog)
  return model ? { engine, model, accountId: accountOf(engine, session, catalog) } : null
}

/** Why the session cannot send as shown: no eligible model at all, or a model
 * its account no longer offers. null when it can. */
export function selectionProblem(
  session: PickerSession,
  catalog: PickerCatalog,
): { kind: 'noModel'; engine: PickerEngine } | { kind: 'unavailable'; model: string } | null {
  const shown = resolveSelection(session, catalog)
  if (!shown) {
    const project = session.projectId ? catalog.projectDefaults[session.projectId] : undefined
    const engine = session.lockedEngine ?? asEngine(session.engine) ?? asEngine(project?.engine) ?? asEngine(catalog.defaultEngine) ?? 'claude'
    return { kind: 'noModel', engine }
  }
  return eligibleIds(shown.engine, shown.accountId, catalog).includes(shown.model) ? null : { kind: 'unavailable', model: shown.model }
}

/** The grouped model menu, values `engine:model`; ★ marks the model the session runs without a pick. */
export function modelGroups(
  session: PickerSession,
  catalog: PickerCatalog,
  labels: Record<PickerEngine, string>,
): (CombinedOption & { isDefault?: boolean })[] {
  const out: CombinedOption[] = []
  for (const engine of session.lockedEngine ? [session.lockedEngine] : ENGINES) {
    const options = eligibleOptions(engine, accountOf(engine, session, catalog), catalog)
    if (!options.length) continue
    out.push({ value: `__group:${engine}`, label: labels[engine], header: true })
    for (const o of options) out.push({ ...o, value: pickValue(engine, o.value), engine })
  }
  const inherited = resolveSelection({ ...session, engine: '', model: '' }, catalog)
  return markDefault(out, inherited ? pickValue(inherited.engine, inherited.model) : '')
}

/** The engine's accounts that can run `model` (the current one stays listed). */
export function accountsForModel(
  engine: PickerEngine,
  model: string,
  current: string | null,
  catalog: PickerCatalog,
): ClaudeAccountChoice[] {
  return catalog.accounts[engine].filter((a) => a.id === current || eligibleIds(engine, a.id, catalog).includes(model))
}
