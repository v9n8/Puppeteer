// Is the account this codex runs on still signed in? Asked once, right after
// `initialize` and before any thread, so a run on an account whose login is
// gone stops at once (no thread, no rollout) instead of failing inside the
// turn. The coded error lets the app mark the account as needing a new login.
import { codexErrorCode } from './model-fallback.mjs'

export const NOT_LOGGED_IN = 'codex_not_logged_in'

// `request` is index.mjs's: it resolves with the whole reply and rejects on
// timeout, which bringUp reports as it is. An error reply has no `result`, so
// the check is skipped: older codex answers -32601, 0.133-style servers -32600
// "unknown variant", and a check that cannot run must not block an account
// that works.
export async function checkAccount(request) {
  const r = (await request('account/read', {}))?.result
  if (r?.requiresOpenaiAuth === true && r.account == null) {
    throw Object.assign(new Error('Codex is not signed in on this account, or its login expired. Sign in to it again in Settings.'), { code: NOT_LOGGED_IN })
  }
}

// The `_puppeteer_error` for a failed bring-up: the sign-in check's plain
// message with its code; anything else (a Node error may carry its own `code`,
// e.g. EPIPE) as its stack, with no code.
export const bringUpFailure = (e) => e?.code === NOT_LOGGED_IN ? { error: e.message, code: NOT_LOGGED_IN } : { error: String(e?.stack || e) }

// The same code on a turn that failed because the login is gone.
export const authCode = (err) => codexErrorCode(err?.codexErrorInfo) === 'unauthorized' ? { code: NOT_LOGGED_IN } : {}
