// Keeps account lists in step across windows: each window has its own stores,
// so a list loaded in the main window would miss an account added from the
// Settings window. The backend emits after every account write (commands/accounts_sync.rs),
// so a change made by a remote Controller arrives the same way.
// Pure on purpose: the Tauri `listen` is passed in (see stores/githubAccounts.ts).

/** Emitted by the backend after an account of `kind` was added, edited, removed or signed in. */
export const ACCOUNTS_CHANGED = 'accounts:changed'

export type AccountKind = 'github' | 'gitlab' | 'aws' | 'azure' | 'google' | 'claude' | 'codex'

/** Payload of a "something of `kind` changed" event; other lists can reuse it with their own event. */
export interface KindChanged<K extends string = string> {
  kind: K
}

type Listen<K extends string> = (event: string, handler: (e: { payload: KindChanged<K> }) => void) => Promise<unknown>

/** Listen once per window; re-read with `refresh` when `event` names `kind`. */
export function startKindSync<K extends string>(
  listen: Listen<K>,
  event: string,
  kind: K,
  refresh: () => Promise<unknown>,
): Promise<unknown> {
  return listen(event, (e) => {
    if (e.payload?.kind !== kind) return
    refresh().catch((err) => console.warn(`[${event}] refresh of ${kind} failed`, err))
  }).catch((err) => console.debug(`[${event}] no event bridge`, err))
}

/** Re-read the `kind` account list whenever the backend reports a change to it. */
export function startAccountsSync(
  listen: Listen<AccountKind>,
  kind: AccountKind,
  refresh: () => Promise<unknown>,
): Promise<unknown> {
  return startKindSync(listen, ACCOUNTS_CHANGED, kind, refresh)
}
