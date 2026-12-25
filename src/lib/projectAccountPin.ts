// A project linked to an account that was removed: the backend runs it on the
// default account, so the project page says so instead of showing a blank pick,
// and the pickers that mirror the backend's account order follow the default too.
// Dependency-free (no Vue, no Pinia), like runAccountLabel.ts.

export interface PinnableAccount {
  id: string
}

export interface MissingPinOption {
  value: string
  label: string
  disabled: true
}

/**
 * True when the project links an account id that is not in `accounts` (a dangling link).
 * An empty list never warns: it is still loading, or with no account at all the run
 * uses the global login, not a default account.
 */
export function isMissingPin(id: string | null | undefined, accounts: readonly PinnableAccount[]): boolean {
  if (!id?.trim() || accounts.length === 0) return false
  return !accounts.some((a) => a.id === id)
}

/**
 * The link a run follows: the linked id while that account exists, else null so the
 * caller falls through to the default, like the backend. Before the list has loaded
 * the id is kept as is.
 */
export function livePin(id: string | null | undefined, accounts: readonly PinnableAccount[], loaded: boolean): string | null {
  if (!id?.trim()) return null
  if (!loaded) return id
  return accounts.some((a) => a.id === id) ? id : null
}

/**
 * The select options plus, for a dangling link, a disabled row valued with that id,
 * so the select shows `warning` instead of a blank placeholder and cannot re-pick it.
 */
export function withMissingPinOption<T extends { value: string; label: string }>(
  options: T[],
  id: string | null | undefined,
  accounts: readonly PinnableAccount[],
  warning: string,
): Array<T | MissingPinOption> {
  if (!id || !isMissingPin(id, accounts)) return options
  return [...options, { value: id, label: warning, disabled: true }]
}
