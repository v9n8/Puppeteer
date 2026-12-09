// The weekday a calendar's first column shows. Pure: `node --test` can load it.

/** JS `Date#getDay()` of the first column: 1 = Monday, 0 = Sunday. */
export type WeekStart = 0 | 1

export const DEFAULT_WEEK_START: WeekStart = 1
