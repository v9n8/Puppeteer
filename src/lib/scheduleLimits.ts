// The drawer's note on the limits of a turn nobody watches (Settings › Limits,
// `runs::unattended`), so the editor says up front what the list's
// "Stopped: time limit reached" chip later reports. Free of Vue / `@/` imports
// so it can be unit-tested with `node --test`.

/** `runs::unattended::DEFAULT_MAX_MINUTES` / `DEFAULT_MAX_TURNS`: what a run gets from a blank or unreadable setting. */
const DEFAULT_MINUTES = 60
const DEFAULT_CALLS = 200
const U32_MAX = 4294967295

export interface LimitsNote {
  key: string
  params: Record<string, number>
}

/** A setting's value as the backend reads it (`unattended::parse`): blank or not a whole number → `fallback`. */
function settingValue(raw: string, fallback: number): number {
  const v = raw.trim()
  if (!/^\+?\d+$/.test(v)) return fallback
  const n = Number(v)
  return n <= U32_MAX ? n : fallback
}

/**
 * i18n key + params of the note from the `unattended_max_minutes` / `unattended_max_turns`
 * settings. A limit set to 0 (none) is left out; with neither there is no note.
 * The call count is `count`, so vue-i18n picks the en singular or plural.
 */
export function limitsNote(minutesSetting: string, callsSetting: string): LimitsNote | null {
  const minutes = settingValue(minutesSetting, DEFAULT_MINUTES)
  const count = settingValue(callsSetting, DEFAULT_CALLS)
  if (minutes > 0 && count > 0) return { key: 'schedules.limits.both', params: { minutes, count } }
  if (minutes > 0) return { key: 'schedules.limits.minutes', params: { minutes } }
  if (count > 0) return { key: 'schedules.limits.calls', params: { count } }
  return null
}
