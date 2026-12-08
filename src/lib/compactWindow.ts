// The auto-compact ceiling of a Claude or Codex session (`runs::compact_window`
// in the backend): its default, the choices Settings lists, and the size rule
// the backend applies before it hands the value to Claude Code or Codex.

/** The ceiling while the setting has no row (this machine never picked one). */
export const DEFAULT_COMPACT_WINDOW = '400k'
/** The listed choices; "" = Off (the engine's own window). */
export const COMPACT_WINDOW_PRESETS: readonly string[] = ['', '300k', '400k']
/** Select value of "Custom…": the value itself is typed into a field. */
export const CUSTOM = '__custom'

/**
 * A whole number without a leading zero, with an optional k / M suffix: the
 * backend's `is_size`, so a value saved here is never dropped there. No range
 * is checked: Claude Code clamps a size to its own bounds, Codex caps it at
 * 90 % of the model's window and its sidecar skips one below 100k.
 */
export function isCompactWindowSize(value: string): boolean {
  return /^[1-9][0-9]*[kKmM]?$/.test(value)
}

/** The select's value for a saved setting: a listed choice, or "Custom…". */
export function compactWindowChoice(saved: string): string {
  return COMPACT_WINDOW_PRESETS.includes(saved) ? saved : CUSTOM
}
