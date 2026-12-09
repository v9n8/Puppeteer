// The weekday a calendar's first column shows. Pure: `node --test` can load it.

/** JS `Date#getDay()` of the first column: 1 = Monday, 0 = Sunday. */
export type WeekStart = 0 | 1

export const DEFAULT_WEEK_START: WeekStart = 1

/** Settings key: 'monday' | 'sunday'. */
export const WEEK_START_SETTING = 'week_start'

/** The stored setting as a week start: 'sunday' → 0; unset or anything else → Monday. */
export function parseWeekStart(raw: unknown): WeekStart {
  return raw === 'sunday' ? 0 : DEFAULT_WEEK_START
}
