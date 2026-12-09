// An open Settings form follows a setting saved elsewhere (a Remote Control
// controller, another window): the shared settings store re-reads on
// `settings:changed` (lib/settingsSync.ts) and the form takes what changed.
// Pure: `node --test` can load it.
import { normalizeColorTheme } from './colorThemes.ts'
import { parseWeekStart } from './weekStart.ts'

/** A stored value as the Settings form shows it (applied on load and when following the store). */
export function normalizeFormSetting(key: string, value: string): string {
  switch (key) {
    // Older backends don't know this key yet; show the default instead of a blank select.
    case 'quit_background_policy':
      return value || 'ask'
    // A removed palette (macos, tahoe…) shows as the one that replaced it.
    case 'color_theme':
      return normalizeColorTheme(value)
    // Calendars read any other value as Monday; show that so one segment is lit.
    case 'week_start':
      return parseWeekStart(value) === 0 ? 'sunday' : 'monday'
    default:
      return value
  }
}

/** The form shows a value for a key that differs from the last saved one (auto-save pending). */
export function isUnsavedEdit(shown: unknown, lastSaved: unknown): boolean {
  return String(shown) !== String(lastSaved)
}

/**
 * The value the form takes for `key` from the store, or `undefined` to leave it.
 * Taken only when the stored value moved away from the last saved one and the
 * form still shows the last saved one: an unsaved edit of the key wins (its
 * pending save writes it).
 */
export function followedSetting(key: string, stored: unknown, shown: string, lastSaved: string): string | undefined {
  if (typeof stored !== 'string') return undefined
  const value = normalizeFormSetting(key, stored)
  if (value === String(lastSaved) || isUnsavedEdit(shown, lastSaved)) return undefined
  return value
}

/** Every key of the form that follows `stored` (see followedSetting). */
export function settingsToFollow<T extends { [K in keyof T]: string }>(
  stored: Record<string, unknown> | null | undefined,
  shown: T,
  lastSaved: T,
): Partial<T> {
  const out: Partial<T> = {}
  if (!stored) return out
  for (const key of Object.keys(lastSaved) as (keyof T & string)[]) {
    const value = followedSetting(key, stored[key], shown[key], lastSaved[key])
    if (value !== undefined) out[key] = value as T[keyof T & string]
  }
  return out
}
