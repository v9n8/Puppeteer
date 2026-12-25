// Ask Codex for reasoning summaries (`summary: 'auto'` on turn/start) so the
// transcript has thinking to show — unless the user's own config sets
// `model_reasoning_summary` (theirs wins, even "none"), the session is a
// no-tools side task, or the config cannot be read.

export function summaryFor({ noTools, config }) {
  if (noTools) return undefined
  if (!config || typeof config !== 'object') return undefined
  if (config.model_reasoning_summary != null) return undefined
  return 'auto'
}

// The field named as the refused one (serde: "unknown field `summary`", or quoted
// "summary"), not just listed: serde's message also lists every expected field,
// so another field's refusal says "expected one of ... `summary` ...". The real
// Codex wording is unverified here (no codex CLI): checked by hand.
const SUMMARY_REFUSAL = /unknown field [`'"]summary[`'"]|[`'"]summary[`'"]\s*(is )?(not (allowed|supported|recognized|expected)|unknown|unexpected)/i

// `refused` is the sidecar's refusedParams predicate (a codex that does not know the field).
export function createTurnSummary({ noTools, cwd, request, note, refused }) {
  let cached = null
  let off = false

  function value() {
    if (noTools || off) return Promise.resolve(undefined)
    cached ??= (async () => {
      const res = await request('config/read', { cwd }).catch((e) => ({ error: { message: e.message } }))
      const config = res?.result?.config
      if (!config || typeof config !== 'object') {
        note(`⚠ Codex config/read failed (${res?.error?.message || 'no config'}); reasoning summaries are not requested.`, 'warn')
        return undefined
      }
      return summaryFor({ noTools, config })
    })()
    return cached
  }

  // Mutates `params` so a resend of the same object carries `summary` as accepted.
  async function send(params, sendFn) {
    const summary = await value()
    if (summary) params.summary = summary
    // Only a refusal of `summary` itself: another field's refusal must not be resent.
    const resent = (r) => !!params.summary && refused(r) && SUMMARY_REFUSAL.test(r.error.message || '')
    // `resent` lets the mode switch skip its report of a send that goes again.
    const res = await sendFn(params, { resent })
    if (!resent(res)) return res
    delete params.summary
    const retry = await sendFn(params)
    if (!retry?.error) {
      off = true
      note(`⚠ This Codex does not take reasoning summaries (${res.error.message}); they are not requested.`, 'warn')
    }
    return retry
  }

  return { value, send }
}
