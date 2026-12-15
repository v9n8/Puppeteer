// The composer's account menu (UR-55): names only, ✓ on the account the
// Session runs on, ★ on the account a run gets when it picks none, and the
// expired logins and the accounts that cannot run the Session's model locked.
// Pure, so tests cover it.
import type { AccountLock } from './sessionSelection'

/** One account the menu offers (useRunComposer `accountChoices`). */
export interface AccountChoice {
  /** The id to save; null = the one login there is (no account set up), not a choice. */
  value: string | null
  label: string
  /** The usage row key (`claude:<id>`, `codex`, …), null when it has none. */
  usageKey: string | null
  /** Why this account cannot run the session's model (listed, not a choice). Omitted / null = it can. */
  lock?: AccountLock | null
}

export interface AccountMenuRow extends AccountChoice {
  isDefault: boolean
  isCurrent: boolean
  expired: boolean
  /** Listed but locked: cannot run the session's model. An expired login shows as expired instead. */
  unavailable: boolean
  /** The i18n key of why it is locked (shown in the row, `{model}` = the session's model); null when not `unavailable`. */
  reasonKey: string | null
  /** What a click saves: '' = back to the default; null = nothing to change. */
  pick: string | null
}

/**
 * `defaultId`: the account a run with no pick runs on (the Project's, else the
 * global default, for either engine). `selectedId`: the
 * run's own pick, '' when it has none. A run with no pick sits on the ★ row,
 * so clicking that row changes nothing; from another account it saves '' (the
 * run follows the default again, as the old "Default" row did).
 */
export function accountMenuRows(
  choices: readonly AccountChoice[],
  defaultId: string,
  selectedId: string,
  isExpired: (usageKey: string | null) => boolean = () => false,
): AccountMenuRow[] {
  const current = selectedId || defaultId
  return choices.map((c) => {
    const isDefault = c.value !== null && c.value === defaultId
    const isCurrent = c.value === null || c.value === current
    const expired = isExpired(c.usageKey)
    const reasonKey = isCurrent || expired || !c.lock ? null : LOCK_REASONS[c.lock]
    const unavailable = reasonKey !== null
    const pick = isCurrent || expired || unavailable ? null : isDefault ? '' : c.value
    return { ...c, isDefault, isCurrent, expired, unavailable, reasonKey, pick }
  })
}

// Only a scanned list that lacks the model names it; otherwise neutral copy.
const LOCK_REASONS: Record<AccountLock, string> = {
  model: 'run.accountMenu.modelUnavailable',
  noModel: 'run.accountMenu.noModel',
  unknown: 'run.accountMenu.modelsUnknown',
}

/** The id of row `index`'s reason, for its `aria-describedby`; `prefix` is the menu's useId(). */
export function accountReasonId(prefix: string, index: number): string {
  return `${prefix}-reason-${index}`
}

/**
 * The menu's accounts of one engine, in store order: a picked account that no
 * longer exists first (labelled `missingLabel`, current, always available), then
 * every account, with `lockOf`'s reason when it cannot run the session's model.
 * No "Default" row: picking the ★ account clears the pick (accountMenuRows).
 */
export function engineAccountChoices(
  engine: 'claude' | 'codex',
  accounts: readonly { id: string; label: string }[],
  pickedId: string | null,
  missingLabel: string,
  lockOf: (accountId: string) => AccountLock | null,
): AccountChoice[] {
  const out: AccountChoice[] = []
  if (pickedId && !accounts.some((acc) => acc.id === pickedId)) {
    out.push({ value: pickedId, label: missingLabel, usageKey: null })
  }
  for (const acc of accounts) {
    out.push({ value: acc.id, label: acc.label, usageKey: `${engine}:${acc.id}`, lock: lockOf(acc.id) })
  }
  return out
}

/** What `set_run_claude_account` / `set_run_codex_account` did to the live process. */
export type AccountSwitchOutcome = 'applied' | 'after_turn' | 'restarted'

const SWITCH_TOASTS: Record<'claude' | 'codex', Record<AccountSwitchOutcome, string>> = {
  claude: {
    applied: 'run.claudeAccountUpdated',
    after_turn: 'run.claudeAccountUpdatedNextTurn',
    restarted: 'run.claudeAccountUpdatedRestarted',
  },
  codex: {
    applied: 'run.codexAccountUpdated',
    after_turn: 'run.codexAccountUpdatedNextTurn',
    restarted: 'run.codexAccountUpdatedRestarted',
  },
}

/** The i18n key of the toast after an account switch. */
export function accountSwitchToastKey(engine: 'claude' | 'codex', outcome: AccountSwitchOutcome): string {
  return SWITCH_TOASTS[engine][outcome]
}
