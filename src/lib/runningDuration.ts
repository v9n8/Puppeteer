// How a running counter shows a duration: a ticking clock (agents panel,
// background tasks, the cards of a live run) or a running value the engine
// reported. Whole seconds, floored like a clock, in the spaced style of
// lib/turnActivity formatActivityDuration, so from one minute on a row reads
// the same before and after it finishes. Free of Vue / `@/` imports so it can
// be unit-tested with `node --test`.

/** A running duration as a ticking counter shows it: "9s", "2m 10s", "1h 05m"; never negative. */
export function formatRunningDuration(ms: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000))
  const pad = (n: number) => String(n).padStart(2, '0')
  if (secs < 60) return `${secs}s`
  const mins = Math.floor(secs / 60)
  if (mins < 60) return `${mins}m ${pad(secs % 60)}s`
  return `${Math.floor(mins / 60)}h ${pad(mins % 60)}m`
}
