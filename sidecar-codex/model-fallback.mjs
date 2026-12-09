// What a Codex turn does when it fails because Codex servers are overloaded:
// first it is sent again on the same model, up to 5 times with growing waits
// (overload-retry.mjs); if it still fails, it runs once more on the fallback
// model (PUPPETEER_CODEX_FALLBACK_MODEL, setting `codex_fallback_model`), like
// Claude's --fallback-model. Only codes proven to mean "this model can't serve
// now" retry; quota, auth, network and unknown codes would fail the same way
// on any model. A turn that ran a tool is never sent again: its tools could
// run twice.
import { MAX_OVERLOAD_RETRIES, nextOverloadRetry, overloadWaitScale } from './overload-retry.mjs'

const RETRYABLE = new Set(['serverOverloaded'])

// `codexErrorInfo` is a bare code ("usageLimitExceeded") or, for the codes that
// carry an HTTP status, a one-key object ({ httpConnectionFailed: { httpStatusCode } }).
export function codexErrorCode(info) {
  if (typeof info === 'string') return info
  if (info && typeof info === 'object') return Object.keys(info)[0] ?? null
  return null
}

// Hooks for index.mjs: `model` and `params` on every turn start, `toolRan` on
// every tool_use, `holds` on a final `error` notification, `retry` on
// turn/completed, `cancel` on Stop.
// `report` shows a held failure the turn did not end on (e.g. interrupted
// after the overload); `restart(args)` starts the turn again with startTurn's
// arguments; `idle` marks that no turn is in flight while a retry waits.
export function createModelFallback(env, noTools, note, report = () => {}, { restart, idle = () => {}, schedule = setTimeout, clear = clearTimeout } = {}) {
  const fallback = noTools ? null : env.PUPPETEER_CODEX_FALLBACK_MODEL?.trim() || null
  const scale = overloadWaitScale(env)
  // The turn's startTurn arguments and model; `skip` for slash calls and verify
  // rounds; `used` once this turn was retried on the fallback; `restore` names
  // the main model on the next turn, since Codex may keep a turn's model for
  // later turns.
  let args = null, main = null, skip = true, pending = false, used = null, restore = null, held = null
  // Same-model retries made, a tool_use seen, Stop pressed, the waiting timer,
  // `replay` when the next start resends `sent` (the turn's params) as is.
  let attempt = 0, ran = false, stopped = false, timer = null, replay = false, sent = null
  const overloaded = (err) => !noTools && !skip && !ran && !stopped && !used &&
    RETRYABLE.has(codexErrorCode(err?.codexErrorInfo))
  const wait = (err) => overloaded(err) ? nextOverloadRetry(attempt, ran, skip) : null
  const eligible = (err) => overloaded(err) && (wait(err) != null || (!!fallback && !!main && fallback !== main))
  return {
    // The model for this turn/start, or undefined to leave Codex's choice.
    model(startArgs, slashOrVerify, turnModel) {
      if (pending) { pending = false; return fallback }
      if (replay) return
      // A verify round (startTurn's `again`) belongs to the turn: it stays on
      // the model the turn ran on, so the result's model is true.
      if (startArgs[3]) { skip = true; return used || undefined }
      // Without the onStarted callback: the retry is the same turn to the user.
      args = [...startArgs].slice(0, 5)
      skip = slashOrVerify; main = turnModel; used = held = null
      attempt = 0; ran = stopped = false
      if (restore && !skip) { const m = restore; restore = null; return m }
    },
    // The turn/start params: a retry sends the failed try's again (same input,
    // framing seed included), only its model may change.
    // Not rolled back first (dropLastTurns): nothing here shows whether Codex
    // keeps a failed turn's user message in the thread, and a rollback of a turn
    // it did not keep would drop the turn before it. Duplicates in the history
    // after an overload are checked by hand.
    params(p) {
      if (!replay) return (sent = p)
      replay = false
      return sent
    },
    toolRan() { ran = true },
    // A failure that will be retried is not reported, nor a late overload
    // during the wait; any other error during the wait is reported.
    holds(err) { return (!!timer && RETRYABLE.has(codexErrorCode(err?.codexErrorInfo))) || (eligible(err) && !!(held = err)) },
    // True when the turn goes on: a same-model retry is waiting, or the
    // fallback try has started.
    retry(p) {
      const failed = p.turn?.status === 'failed'
      const err = p.turn?.error || held
      const ms = failed ? wait(err) : null
      if (ms != null) {
        attempt++; held = null
        note(`Codex is overloaded, retrying (${attempt}/${MAX_OVERLOAD_RETRIES}) in ${ms / 1000} s`, 'warn')
        idle()
        timer = schedule(() => { timer = null; replay = true; restart(args) }, ms * scale)
        return true
      }
      if (failed && eligible(err)) {
        used = fallback; pending = replay = true; restore = main; held = null
        note(`Retried on ${fallback}`, 'info')
        restart(args)
        return true
      }
      // A failed end reports its own error (endTurn); any other end would drop it.
      if (held && !failed) report(held)
      held = null
      return false
    },
    // Stop: no more retries for this turn. True when it cancelled a waiting
    // retry, so the caller ends the turn itself (there is none to interrupt).
    cancel() {
      stopped = true
      if (!timer) return false
      clear(timer); timer = null
      return true
    },
    get used() { return used },
    // A retry keeps the turn's budget and clock.
    get retried() { return !!used || attempt > 0 },
  }
}
