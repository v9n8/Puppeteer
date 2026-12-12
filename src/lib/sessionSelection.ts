// A draft's engine column is only a creation-time hint. Its first turn and
// all composer controls must use the same current, account-scoped choice.
import type { AccountKind } from './engineAccounts'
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

export function sessionSelection(
  run: SessionRow,
  picks: Record<string, SessionPick>,
  defaultEngine: string,
  accounts: Record<AccountKind, string | null>,
  catalog: {
    defaultModel(engine: AccountKind, projectId: string, accountId: string | null): string | null
    offered(engine: AccountKind, current: null, projectId: string, accountId: string | null): { value: string }[]
  },
): SessionSelection {
  const locked = !!(run.started_at || run.session_id || run.status === 'running')
  const pick = picks[run.id]
  const preferred = locked ? run.engine : pick?.engine || defaultEngine
  let engine: AccountKind = preferred === 'codex' ? 'codex' : 'claude'
  function source(kind: AccountKind) {
    const accountId = run[`${kind}_account_id`] || accounts[kind]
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
