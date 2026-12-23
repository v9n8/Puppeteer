// One failure of a turn, shown once. Claude's SDK re-throws a failed result
// after it (the sidecar's `_puppeteer_error`; older logs also carry the
// stack), and Codex sends `_puppeteer_error` before its failed result: either
// way the app writes the same reason as a stderr `error` line next to the red
// result.
// Only lines whose content repeats a failed result of the same turn go; any
// other error stays. Kept free of Vue / DOM / `@/` imports so it can be
// unit-tested with `node --test`.
import type { StreamEntry, StreamState } from './streamEvents'
import { sdkErrorResultText, splitStack } from './turnFailure'

/**
 * Comparison key of an error text: without its stack frames and the SDK's
 * wrapper prefix, with `; ` and newlines alike (the SDK joins a result's
 * `errors` with "; ", `failedResultReasons` with "\n") and whitespace collapsed.
 */
export function errorKey(text: string): string {
  const inner = sdkErrorResultText(text) ?? splitStack(text).head
  return inner.replace(/;\s/g, ' ').replace(/\s+/g, ' ').trim()
}

/** Index of the first entry of the turn that holds `end`: right after the latest `user` entry before it. */
function turnStart(entries: readonly StreamEntry[], end: number): number {
  for (let i = end; i >= 0; i--) if (entries[i].kind === 'user') return i + 1
  return 0
}

/**
 * Reason of the failed result at `at`, '' when it did not fail. A result whose
 * text equals the turn's last assistant text is stored blank (lib/streamResult):
 * that text is then its reason (Claude's synthetic "API Error: …" message).
 */
function failedResultReason(entries: readonly StreamEntry[], start: number, at: number): string {
  const result = entries[at]
  if (result.kind !== 'result' || !result.is_error) return ''
  if (result.text) return result.text
  for (let i = at - 1; i >= start; i--) {
    const e = entries[i]
    if (e.kind === 'text') return e.text
  }
  return ''
}

/**
 * True when an error with key `key` repeats `reason`, whole or its first line:
 * the app writes a multi-line reason raw after `[stderr]`, so a saved log
 * keeps only its first line as the error entry.
 */
function repeats(key: string, reason: string): boolean {
  if (!key || !reason) return false
  return key === errorKey(reason) || key === errorKey(reason.split('\n', 1)[0])
}

/** True when `text` repeats a failed result of the turn the entries end in. */
export function echoesTurnResult(entries: readonly StreamEntry[], text: string): boolean {
  const key = errorKey(text)
  if (!key) return false
  const start = turnStart(entries, entries.length - 1)
  for (let i = entries.length - 1; i >= start; i--) {
    if (repeats(key, failedResultReason(entries, start, i))) return true
  }
  return false
}

/**
 * Call right after a `result` is pushed: when it failed, remove the earlier
 * `error` entries of its turn that repeat it, and shift `toolIndex` past them.
 */
export function dropEchoedErrors(state: Pick<StreamState, 'entries' | 'toolIndex'>): void {
  const { entries } = state
  const at = entries.length - 1
  const start = turnStart(entries, at)
  const reason = at >= 0 ? failedResultReason(entries, start, at) : ''
  if (!reason) return
  for (let i = at - 1; i >= start; i--) {
    const e = entries[i]
    if (e.kind !== 'error' || !repeats(errorKey(e.text), reason)) continue
    entries.splice(i, 1)
    for (const [id, idx] of state.toolIndex) if (idx > i) state.toolIndex.set(id, idx - 1)
  }
}
