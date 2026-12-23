// The "hooks are off" notice the Claude sidecar logs at every CLI start when the
// user has hooks of their own (sidecar/run-settings.mjs HOOKS_OFF_TEXT): a session
// log shows its first one only, the side chat none, and the session bar a fixed
// chip instead. Kept free of Vue / Tauri / `@/` imports for `node --test`.
import type { StreamEntry } from './streamEvents'

// Opening words of HOOKS_OFF_TEXT. Old logs carry no dedicated code, so the
// notice is known by its words (a test ties them to the sidecar constant).
const HOOKS_OFF_PREFIX = 'Your Claude Code hooks are off in this Puppeteer session'
// A raw log line forwarded as text (the Controller's live lines) keeps its tag.
const LOG_TAG = /^\[log:[a-z]+\]\s?/

export function isHooksOffLog(e: StreamEntry): boolean {
  return e.kind === 'log' && e.text.replace(LOG_TAG, '').startsWith(HOOKS_OFF_PREFIX)
}

export function hasHooksOff(entries: readonly StreamEntry[]): boolean {
  return entries.some(isHooksOffLog)
}

/** Indices of every notice after the first: the log hides them (its entries stay as they are). */
export function hooksOffRepeats(entries: readonly StreamEntry[]): Set<number> {
  const repeats = new Set<number>()
  let seen = false
  entries.forEach((e, i) => {
    if (!isHooksOffLog(e)) return
    if (seen) repeats.add(i)
    seen = true
  })
  return repeats
}

/** `hidden` plus the repeats; `hidden` itself when there are none, so memos keyed on it stay. */
export function withHooksOffRepeats(hidden: ReadonlySet<number>, entries: readonly StreamEntry[]): ReadonlySet<number> {
  const repeats = hooksOffRepeats(entries)
  if (!repeats.size) return hidden
  for (const i of hidden) repeats.add(i)
  return repeats
}

/**
 * The run the chip is on for: set once the run's log shows the notice, kept
 * while that run is viewed (its notice may be paged out later), dropped on
 * another run until that one shows it too.
 */
export function hooksOffSeenRun(prev: string | null, runId: string | null, entries: readonly StreamEntry[]): string | null {
  if (!runId) return null
  if (prev === runId) return prev
  return hasHooksOff(entries) ? runId : null
}
