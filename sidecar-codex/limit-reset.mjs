// TR-06: a Codex turn the plan quota refused, and when it may try again. The
// broker reads `limit_blocked` / `limit_resets_at` on the failed turn's
// `result` (src-tauri/src/runs/limit_detect.rs); it prefers the
// `account/rateLimits` window when one is spent, and uses this parsed time
// only otherwise. No time found → no `limit_resets_at` → the app arms nothing.

// codexErrorInfo is a bare code ('usageLimitExceeded') or a one-key object
// ({ responseStreamDisconnected: { httpStatusCode: 429 } }).
export function isUsageLimit(info) {
  if (info === 'usageLimitExceeded') return true
  if (!info || typeof info !== 'object') return false
  const [code, detail] = Object.entries(info)[0] ?? []
  if (code === 'usageLimitExceeded') return true
  return detail?.httpStatusCode === 429
}

// Codex prints minutes only, so a reset a few seconds away can read as a
// minute already begun: only a time more than this far past means tomorrow.
const SAME_DAY_SLACK_MS = 5 * 60 * 1000

// "Try again at 3:37 PM." / "try again at 15:37" in local time, as ISO UTC.
// A time well past today means tomorrow. null when there is none.
export function parseTryAgainAt(text, now = new Date()) {
  const m = /try again at\s+(\d{1,2})(?::(\d{2}))?\s*([ap])?\.?\s*(m\.?)?/i.exec(String(text ?? ''))
  if (!m) return null
  let hour = Number(m[1])
  const minute = m[2] == null ? 0 : Number(m[2])
  const half = m[3] && m[4] ? m[3].toLowerCase() : null
  if (half) {
    if (hour < 1 || hour > 12) return null
    hour = (hour % 12) + (half === 'p' ? 12 : 0)
  } else if (m[2] == null) {
    // A bare "at 3" names no clock time.
    return null
  }
  if (hour > 23 || minute > 59) return null
  const at = new Date(now)
  at.setHours(hour, minute, 0, 0)
  if (at.getTime() < now.getTime() - SAME_DAY_SLACK_MS) at.setDate(at.getDate() + 1)
  return at.toISOString()
}

// The fields to put on a failed turn's result.
export function limitFields(turnError, now = new Date()) {
  if (!turnError || typeof turnError !== 'object' || !isUsageLimit(turnError.codexErrorInfo)) return {}
  const text = `${turnError.message ?? ''} ${turnError.additionalDetails ?? ''}`
  const at = parseTryAgainAt(text, now)
  return at ? { limit_blocked: true, limit_resets_at: at } : { limit_blocked: true }
}
