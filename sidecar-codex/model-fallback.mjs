// The Codex fallback model (PUPPETEER_CODEX_FALLBACK_MODEL, setting
// `codex_fallback_model`): a turn that fails because Codex servers are
// overloaded runs once more on the fallback, like Claude's --fallback-model.
// Only codes proven to mean "this model can't serve now" retry; quota, auth,
// network and unknown codes would fail the same way on any model.
const RETRYABLE = new Set(['serverOverloaded'])

// Hooks for index.mjs: `model` on every turn start, `holds` on a final `error`
// notification, `retry` on turn/completed.
// `codexErrorCode` is index.mjs's parser of `codexErrorInfo`; `report` shows a
// held failure the turn did not end on (e.g. interrupted after the overload).
export function createModelFallback(env, noTools, note, codexErrorCode, report = () => {}) {
  const fallback = noTools ? null : env.PUPPETEER_CODEX_FALLBACK_MODEL?.trim() || null
  // The turn's startTurn arguments and model; `skip` for slash calls and verify
  // rounds; `used` once this turn was retried; `restore` names the main model
  // on the next turn, since Codex may keep a turn's model for later turns.
  let args = null, main = null, skip = true, pending = false, used = null, restore = null, held = null
  const eligible = (err) => !!fallback && !skip && !used && !!main && fallback !== main &&
    RETRYABLE.has(codexErrorCode(err?.codexErrorInfo))
  return {
    // The model for this turn/start, or undefined to leave Codex's choice.
    model(startArgs, slashOrVerify, turnModel) {
      if (pending) { pending = false; return fallback }
      // A verify round (startTurn's `again`) belongs to the turn: it stays on
      // the model the turn ran on, so the result's model is true.
      if (startArgs[3]) { skip = true; return used || undefined }
      // Without the onStarted callback: the retry is the same turn to the user.
      args = [...startArgs].slice(0, 5)
      skip = slashOrVerify; main = turnModel; used = held = null
      if (restore && !skip) { const m = restore; restore = null; return m }
    },
    // A failure that will be retried is not reported.
    holds(err) { return eligible(err) && !!(held = err) },
    // True when the caller should start the turn again with `args`.
    retry(p) {
      const failed = p.turn?.status === 'failed'
      if (failed && eligible(p.turn.error || held)) {
        used = fallback; pending = true; restore = main; held = null
        note(`Retried on ${fallback}`, 'info')
        return true
      }
      // A failed end reports its own error (endTurn); any other end would drop it.
      if (held && !failed) report(held)
      held = null
      return false
    },
    get args() { return args },
    get used() { return used },
  }
}
