// Pure decisions of the Calendar error banner (CalendarErrorBanner.vue): the
// rate-limit countdown with its automatic retry, the name a "sign in again" row
// shows, and where that sign-in happens. No store or Vue import, so
// __tests__/calendarAccountErrors.test.mjs runs them under plain node.

/** Wait used when Google sent no usable `Retry-After`. */
export const RATE_LIMIT_DEFAULT_SECS = 30

/** The fields of a store `AccountError` these helpers read. */
export interface AccountErrorLike {
  account_id: string
  account_label: string
  code: string
  retry_after_secs: number | null
}

/** Seconds to wait before retrying a rate-limited account. */
export function retryDelaySecs(err: Pick<AccountErrorLike, 'retry_after_secs'>): number {
  const secs = err.retry_after_secs
  return secs !== null && secs > 0 ? secs : RATE_LIMIT_DEFAULT_SECS
}

/**
 * One tick of the countdown. Deadlines are keyed by the error object: a retry
 * brings new objects (a fresh wait), a cached range brings the same ones (the
 * wait goes on). An error past its deadline is returned in `due` and re-armed,
 * so a retry that fails without a new error never repeats every second. Errors
 * gone from `errors` lose their deadline, so a cleared error is never retried.
 */
export function tickRateLimit<E extends AccountErrorLike>(
  prev: ReadonlyMap<E, number>,
  errors: readonly E[],
  nowMs: number,
): { deadlines: Map<E, number>; due: E[] } {
  const deadlines = new Map<E, number>()
  const due: E[] = []
  for (const err of errors) {
    if (err.code !== 'rate_limit') continue
    let deadline = prev.get(err) ?? nowMs + retryDelaySecs(err) * 1000
    if (deadline <= nowMs) {
      due.push(err)
      deadline = nowMs + retryDelaySecs(err) * 1000
    }
    deadlines.set(err, deadline)
  }
  return { deadlines, due }
}

/** Whole seconds left until `deadlineMs`, from the clock (a throttled timer cannot drift it). */
export function secondsLeft(deadlineMs: number, nowMs: number): number {
  return Math.max(0, Math.ceil((deadlineMs - nowMs) / 1000))
}

/** The name a "sign in again" row shows: the account's email, else its label. */
export function accountDisplayName(
  accounts: readonly { id: string; email: string }[],
  err: Pick<AccountErrorLike, 'account_id' | 'account_label'>,
): string {
  return accounts.find(a => a.id === err.account_id)?.email || err.account_label
}

export type ReloginTarget = { kind: 'inPlace'; accountId: string } | { kind: 'settings' }

/**
 * Where "sign in again" happens: in place in the main window when the row is
 * about exactly one account; Settings › Connections › Google from the
 * detached Calendar window, or when the row names no single account.
 */
export function reloginTarget(standalone: boolean, accountIds: readonly string[]): ReloginTarget {
  if (standalone || accountIds.length !== 1) return { kind: 'settings' }
  return { kind: 'inPlace', accountId: accountIds[0] }
}
