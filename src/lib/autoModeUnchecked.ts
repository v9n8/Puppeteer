// FU-58: the Claude CLI sets `is_error` on a turn that completed when auto
// mode could not check some actions (e.g. a PreToolUse hook rewrote a command
// after the classifier reviewed it). Such a turn is not a failure; the CLI
// text stays visible as a muted note. Same rule as
// src-tauri/src/runs/auto_mode_unchecked.rs. Kept free of Vue / DOM / `@/`
// imports so it can be unit-tested with `node --test`.

export const AUTO_MODE_UNCHECKED_MARKER = '[auto_mode_unchecked]'

/**
 * The CLI texts of a `result` whose only errors are auto-mode skips, else null:
 * `subtype` is "success" and every `errors` entry is a string with the marker.
 * Any other error (or an `error_*` subtype) keeps the turn failed.
 */
export function autoModeUncheckedReasons(e: Record<string, unknown>): string[] | null {
  if (e.subtype !== 'success' || !Array.isArray(e.errors) || e.errors.length === 0) return null
  const errors: unknown[] = e.errors
  if (!errors.every((x) => typeof x === 'string' && x.includes(AUTO_MODE_UNCHECKED_MARKER))) return null
  return errors.map((x) => String(x).trim())
}
