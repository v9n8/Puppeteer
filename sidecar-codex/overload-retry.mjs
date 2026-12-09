// Same-model retry of a Codex turn that failed because the servers are
// overloaded: up to MAX_OVERLOAD_RETRIES more tries, waiting longer each time.
// A turn that already ran a tool is never sent again (its tools could run
// twice), and neither is a slash call such as /compact.
export const MAX_OVERLOAD_RETRIES = 5

// The wait in ms before the next retry, or null when no retry is allowed.
// `attempt` is the number of retries already made.
export function nextOverloadRetry(attempt, turnHadTools, isCompact) {
  if (turnHadTools || isCompact || attempt >= MAX_OVERLOAD_RETRIES) return null
  return Math.min(2000 * 2 ** attempt, 30000)
}

// PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE (tests only) shortens the waits; it is
// clamped to [0, 1] so it can never make them longer.
export function overloadWaitScale(env) {
  const raw = env.PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE
  const n = Number(raw)
  return raw && Number.isFinite(n) ? Math.min(1, Math.max(0, n)) : 1
}
