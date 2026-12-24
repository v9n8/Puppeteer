// A draft's engine column is only a creation-time hint. Its first turn and
// all composer controls must use the same current, account-scoped choice.
import type { AccountKind } from './engineAccounts'
import type { CombinedOption, SelectOption } from './engineOptions'
import { markDefault } from './defaultMark.ts'
import type { SourceStatus } from './modelCatalog'
import type { PickerEngine, PickerModelRow } from './modelPicker'
import type { RunRecord } from '@/stores/runs'

export interface SessionPick {
  engine: string
  model: string
}

type SessionRow = Pick<RunRecord, 'id' | 'project_id' | 'engine' | 'model' | 'started_at' | 'session_id'
  | 'claude_account_id' | 'codex_account_id' | 'status'>

export interface SessionSelection {
  runId: string
  projectId: string
  engine: AccountKind
  accountId: string | null
  model: string
  locked: boolean
  ready: boolean
}

export interface SessionCatalog {
  defaultModel(engine: AccountKind, projectId: string, accountId: string | null): string | null
  offered(engine: AccountKind, current: null, projectId: string, accountId: string | null): SelectOption[]
}

/** The account a run of `kind` uses: its own pick, else the project's, else the default one. */
export function accountFor(run: SessionRow, accounts: Record<AccountKind, string | null>, kind: AccountKind): string | null {
  return run[`${kind}_account_id`] || accounts[kind]
}

export function sessionSelection(
  run: SessionRow,
  picks: Record<string, SessionPick>,
  defaultEngine: string,
  accounts: Record<AccountKind, string | null>,
  catalog: SessionCatalog,
): SessionSelection {
  const locked = !!(run.started_at || run.session_id || run.status === 'running')
  const pick = picks[run.id]
  const preferred = locked ? run.engine : pick?.engine || defaultEngine
  let engine: AccountKind = preferred === 'codex' ? 'codex' : 'claude'
  function source(kind: AccountKind) {
    const accountId = accountFor(run, accounts, kind)
    return { accountId, fallback: catalog.defaultModel(kind, run.project_id, accountId) }
  }
  let { accountId, fallback } = source(engine)
  if (!locked && !pick?.engine && !fallback) {
    const other = engine === 'claude' ? 'codex' : 'claude'
    const alternate = source(other)
    if (alternate.fallback) {
      engine = other
      accountId = alternate.accountId
      fallback = alternate.fallback
    }
  }
  const model = (pick?.engine === engine && pick.model) || (locked && run.model) || fallback || ''
  const ready = !!model && catalog.offered(engine, null, run.project_id, accountId).some(o => o.value === model)
  return { runId: run.id, projectId: run.project_id, engine, accountId, model, locked, ready }
}

export function sameSelection(a: SessionSelection | null, b: SessionSelection | null): boolean {
  return !!a?.ready && !!b?.ready && a.runId === b.runId && a.projectId === b.projectId
    && a.engine === b.engine && a.model === b.model && a.accountId === b.accountId && a.locked === b.locked
}

export function launchSelection(selection: SessionSelection) {
  return {
    engineOverride: selection.engine,
    modelOverride: selection.model,
    expectedAccountId: selection.accountId ?? '', // empty selects native, omitted means resolve on host
  }
}

// The session menu names a model by engine and full ID together, so the same
// ID (or the same display name) under two engines never picks the wrong one.
export function pickValue(engine: AccountKind, model: string): string {
  return `${engine}:${model}`
}

export function parsePick(value: string): { engine: AccountKind; model: string } | null {
  const at = value.indexOf(':')
  const engine = value.slice(0, at)
  return at > 0 && (engine === 'claude' || engine === 'codex') ? { engine, model: value.slice(at + 1) } : null
}

/**
 * The session menu: one group per engine this session may use, each with the
 * models its account for this session discovered. A started session lists only
 * its own engine; an engine with nothing eligible has no group. ★ marks, in each
 * group, what that engine runs without a pick (its default for this project and
 * account), whatever the selected model or the default launch engine.
 */
export function sessionModelGroups(
  selection: SessionSelection,
  run: SessionRow,
  accounts: Record<AccountKind, string | null>,
  catalog: SessionCatalog,
  labels: Record<AccountKind, string>,
): (CombinedOption & { isDefault?: boolean })[] {
  const engines: AccountKind[] = selection.locked ? [selection.engine] : ['claude', 'codex']
  const out: (CombinedOption & { isDefault?: boolean })[] = []
  for (const kind of engines) {
    const accountId = accountFor(run, accounts, kind)
    const options = catalog.offered(kind, null, run.project_id, accountId)
    if (!options.length) continue
    const fallback = catalog.defaultModel(kind, run.project_id, accountId)
    out.push({ value: `__group:${kind}`, label: labels[kind], header: true })
    out.push(...markDefault(options.map((o) => ({ ...o, value: pickValue(kind, o.value), engine: kind })), fallback ? pickValue(kind, fallback) : ''))
  }
  return out
}

/** The session menu as the model picker's rows: no group headers, the bare model ID beside its engine. */
export function pickerModelRows(options: readonly (CombinedOption & { isDefault?: boolean })[]): PickerModelRow[] {
  const rows: PickerModelRow[] = []
  for (const o of options) {
    const pick = o.header ? null : parsePick(o.value)
    if (pick) rows.push({ engine: pick.engine, id: pick.model, displayName: o.displayName, isDefault: !!o.isDefault })
  }
  return rows
}

/** The Side chat's picker rows: one engine's offered models, ★ on what it runs without a pick. */
export function offeredPickerRows(engine: PickerEngine, options: readonly SelectOption[], fallback: string): PickerModelRow[] {
  return markDefault(options, fallback).map((o) => ({ engine, id: o.value, displayName: o.displayName, isDefault: !!o.isDefault }))
}

/**
 * The engines on the picker's rail: each one this session's account for it has
 * eligible models for. Unlike the menu, a started session keeps the other
 * engine: the picker shows it disabled, with the reason.
 */
export function sessionPickerEngines(run: SessionRow, accounts: Record<AccountKind, string | null>, catalog: SessionCatalog): AccountKind[] {
  const engines: AccountKind[] = ['claude', 'codex']
  return engines.filter((kind) => catalog.offered(kind, null, run.project_id, accountFor(run, accounts, kind)).length > 0)
}

/**
 * The engine a started Session's header offers to switch to (the engine switch dialog), or null for no button.
 * Only a started session run with the hand-off on, whose other engine has models for this run's account
 * (`enginesWithModels` = the picker rail's engines), and never in a session window: that window is bound to
 * its one run, and both dialog choices load another run.
 */
export function engineSwitchTarget(input: {
  selection: Pick<SessionSelection, 'engine' | 'locked'> | null
  isSession: boolean
  enginesWithModels: readonly AccountKind[]
  handoffOn: boolean
  sessionWindow: boolean
}): AccountKind | null {
  const { selection, isSession, enginesWithModels, handoffOn, sessionWindow } = input
  if (!selection?.locked || !isSession || !handoffOn || sessionWindow) return null
  const other: AccountKind = selection.engine === 'claude' ? 'codex' : 'claude'
  return enginesWithModels.includes(other) ? other : null
}

/** Whether account `accountId` of the session's engine can run its exact model (its current account always can). */
export function accountRunsModel(selection: SessionSelection, catalog: SessionCatalog, accountId: string): boolean {
  return accountId === selection.accountId
    || catalog.offered(selection.engine, null, selection.projectId, accountId).some((o) => o.value === selection.model)
}

/** Why an account cannot run the session's model: none chosen, its model list not known yet, or its list lacks the model. */
export type AccountLock = 'noModel' | 'unknown' | 'model'

/**
 * Why account `accountId` cannot run the session's exact model; null = it can.
 * Only a finished scan (`status` 'ready' or 'empty', in memory) is evidence that
 * it lacks the model; loading, scanning, failed or never scanned is not known yet.
 */
export function accountLock(
  selection: SessionSelection,
  catalog: SessionCatalog & { status(engine: AccountKind, projectId: string, accountId: string | null): SourceStatus },
  accountId: string,
): AccountLock | null {
  if (accountRunsModel(selection, catalog, accountId)) return null
  if (!selection.model) return 'noModel'
  const status = catalog.status(selection.engine, selection.projectId, accountId)
  return status === 'ready' || status === 'empty' ? 'model' : 'unknown'
}
