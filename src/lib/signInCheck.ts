// The sign-in check before the first run (backend `check_engine_sign_in`): one
// call per engine and login source (an account, or the CLI's global login)
// until the app closes, so later sends and remounted composers run no second
// `auth status` / `login status`. `true` signed in, `false` signed out, `null`
// could not check (the UI then shows nothing; a failed send still explains
// itself). A saved account whose row changes (signed in, validated) is asked
// again once. Pure: the caller passes the backend call and the account rows.

export type SignInAnswer = boolean | null
export type SignInRun = (engine: string, accountId: string | null) => Promise<SignInAnswer>
/** The parts of a Claude / Codex account row a sign-in changes. */
export interface SignInAccount {
  id: string
  status: string
  last_checked_at: string | null
}

/** One key per engine and login source; NUL cannot appear in either part. */
export function signInKey(engine: string, accountId: string | null): string {
  return `${engine}\0${accountId ?? ''}`
}

export function createSignInChecks() {
  const answers = new Map<string, Promise<SignInAnswer>>()
  const dismissedKeys = new Set<string>()
  const rowStamps = new Map<string, string>()
  return {
    /** The answer for this source, asking `run` only the first time. A failed
     *  `run` is `null` and stays so: no retry on every send. */
    ensure(engine: string, accountId: string | null, run: SignInRun): Promise<SignInAnswer> {
      const key = signInKey(engine, accountId)
      let answer = answers.get(key)
      if (!answer) {
        // The executor runs `run` now, and turns a throw into a rejection too.
        answer = new Promise<SignInAnswer>((resolve) => resolve(run(engine, accountId))).catch(() => null)
        answers.set(key, answer)
      }
      return answer
    },
    /** The accounts of `engine` as the app now lists them. One whose row
     *  changed since the last call (a sign-in in Settings sets its status and
     *  check time) loses its answer, so its next `ensure` asks again. A closed
     *  notice stays closed. */
    noteAccounts(engine: string, accounts: readonly SignInAccount[]) {
      for (const account of accounts) {
        const key = signInKey(engine, account.id)
        const stamp = `${account.status}\0${account.last_checked_at ?? ''}`
        const before = rowStamps.get(key)
        rowStamps.set(key, stamp)
        if (before !== undefined && before !== stamp) answers.delete(key)
      }
    },
    /** The user closed the notice for this source: keep it closed until restart. */
    dismiss(key: string) {
      dismissedKeys.add(key)
    },
    dismissed(key: string): boolean {
      return dismissedKeys.has(key)
    },
  }
}

/** Per window, for the app's lifetime. */
export const signInChecks = createSignInChecks()
