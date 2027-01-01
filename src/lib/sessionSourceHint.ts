// Why a session's model source gives it nothing to send with, in words that
// name the real cause: the account has to sign in again, its scan is running or
// failed, or the list lacks the model. Shared by the main composer, the Side
// chat and the sign-in notice. Returns i18n keys, so it stays pure and tested.
import type { AccountKind } from './engineAccounts'
import type { AccountMenuRow } from './accountMenu'
import type { SourceStatus } from './modelCatalog'
import { engineLabel } from './skillRows.ts'

/** An i18n key and its named params; the caller runs `t(key, params)`. */
export interface LocalText {
  key: string
  params: Record<string, string>
}

interface StoreAccount {
  id: string
  label: string
  status: string
}

export interface SourceFacts {
  engine: AccountKind
  /** The managed account the source belongs to; null = the CLI's own login, or a pinned account that no longer exists. */
  account: { label: string; status: string } | null
  status: SourceStatus
  error: string | null
}

interface FactsCatalog {
  status(engine: AccountKind, projectId: string, accountId: string | null): SourceStatus
  sourceError(engine: AccountKind, projectId: string, accountId: string | null): string | null
}

/** The managed account `accountId` names; null = native login, or a pinned account that no longer exists. */
export function accountOf(accounts: readonly StoreAccount[], accountId: string | null): { label: string; status: string } | null {
  const account = accountId ? accounts.find((a) => a.id === accountId) : undefined
  return account ? { label: account.label, status: account.status } : null
}

/** What the pickers know about one (engine, account) source. */
export function sourceFacts(
  catalog: FactsCatalog,
  accounts: readonly StoreAccount[],
  engine: AccountKind,
  projectId: string,
  accountId: string | null,
): SourceFacts {
  return {
    engine,
    account: accountOf(accounts, accountId),
    status: catalog.status(engine, projectId, accountId),
    error: catalog.sourceError(engine, projectId, accountId),
  }
}

// Only 'ready' can run (the backend lists models of ready accounts only); any
// other status means the account has to sign in again.
function needsSignIn(facts: SourceFacts): facts is SourceFacts & { account: { label: string; status: string } } {
  return !!facts.account && facts.account.status !== 'ready'
}

// A scan in progress or a failed one explains an empty list better than the model does.
function scanText(facts: SourceFacts): LocalText | null {
  const engine = engineLabel(facts.engine)
  if (facts.status === 'scanning') return { key: 'modelSource.scanning', params: { engine } }
  if (facts.status === 'failed') return { key: 'modelSource.failed', params: { engine, error: facts.error ?? '' } }
  return null
}

/** Why the session cannot send as picked (ask only when it cannot). */
export function sessionHint(facts: SourceFacts, model: string): LocalText {
  if (needsSignIn(facts)) return { key: 'errors.sessionAccountSignIn', params: { account: facts.account.label } }
  const scan = scanText(facts)
  if (scan) return scan
  return model
    ? { key: 'errors.sessionModelUnavailable', params: { model } }
    : { key: 'errors.sessionNoModel', params: { engine: engineLabel(facts.engine) } }
}

/**
 * The line under an empty model list; null = the list's own text says enough.
 * `hintShown`: the session's hint (sessionHint) is on screen under the list too.
 * It already names a sign-in or a running / failed scan, so those are not
 * repeated; a scan that found nothing it does not name, so that one stays.
 */
export function emptyListReason(facts: SourceFacts, hintShown: boolean): LocalText | null {
  if (facts.status === 'empty' && !needsSignIn(facts)) return { key: 'modelSource.empty', params: { engine: engineLabel(facts.engine) } }
  if (hintShown) return null
  if (needsSignIn(facts)) return { key: 'modelPicker.accountSignIn', params: { account: facts.account.label } }
  return scanText(facts)
}

/**
 * The account the sign-in notice offers instead: the first account menu row a
 * click switches to (so never the current, a locked or a usage-expired one)
 * whose login is ready, in store order. Its `pick` is what the menu saves
 * ('' for the ★ default).
 */
export function signInSwitchTarget(
  rows: readonly AccountMenuRow[],
  accounts: readonly { id: string; status: string }[],
): AccountMenuRow | null {
  return rows.find((row) => row.pick !== null && accounts.some((a) => a.id === row.value && a.status === 'ready')) ?? null
}
