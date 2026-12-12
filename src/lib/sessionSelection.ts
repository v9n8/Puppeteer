// A draft's engine column is only a creation-time hint. Its first turn and
// all composer controls must use the same current, account-scoped choice.
import type { AccountKind } from './engineAccounts'
import type { CombinedOption, SelectOption } from './engineOptions'
import { markDefault } from './defaultMark.ts'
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
 * its own engine; an engine with nothing eligible has no group. ★ marks what the
 * session runs without a pick.
 */
export function sessionModelGroups(
  selection: SessionSelection,
  run: SessionRow,
  accounts: Record<AccountKind, string | null>,
  catalog: SessionCatalog,
  labels: Record<AccountKind, string>,
  inherited: { engine: AccountKind; model: string } | null,
): (CombinedOption & { isDefault?: boolean })[] {
  const engines: AccountKind[] = selection.locked ? [selection.engine] : ['claude', 'codex']
  const out: CombinedOption[] = []
  for (const kind of engines) {
    const options = catalog.offered(kind, null, run.project_id, accountFor(run, accounts, kind))
    if (!options.length) continue
    out.push({ value: `__group:${kind}`, label: labels[kind], header: true })
    for (const o of options) out.push({ ...o, value: pickValue(kind, o.value), engine: kind })
  }
  return markDefault(out, inherited ? pickValue(inherited.engine, inherited.model) : '')
}

/** The accounts of the session's engine that can run its model (the current one stays listed). */
export function accountsForModel<T extends { id: string }>(
  list: readonly T[],
  selection: SessionSelection,
  catalog: SessionCatalog,
): T[] {
  return list.filter((a) => a.id === selection.accountId
    || catalog.offered(selection.engine, null, selection.projectId, a.id).some((o) => o.value === selection.model))
}
