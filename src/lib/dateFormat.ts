// One date format for the whole app, the same in every language: day first, 24-hour
// clock, local time of the machine. Pure (no Vue / i18n imports) so `node --test` can load it.
// Date-only / list / tooltip variants; relative ages, weekday names and time-only `HH:mm` stay elsewhere.

export type DateInput = Date | string | number

const two = (n: number) => String(n).padStart(2, '0')

function toDate(v: DateInput): Date | null {
  const d = v instanceof Date ? v : new Date(v)
  return Number.isNaN(d.getTime()) ? null : d
}

/** `dd/MM/yyyy`; empty string when `v` is not a date. */
export function formatDate(v: DateInput): string {
  const d = toDate(v)
  return d ? `${two(d.getDate())}/${two(d.getMonth() + 1)}/${d.getFullYear()}` : ''
}

/** `HH:mm` (24-hour); empty string when `v` is not a date. */
export function formatTime(v: DateInput): string {
  const d = toDate(v)
  return d ? `${two(d.getHours())}:${two(d.getMinutes())}` : ''
}

/** `dd/MM/yyyy HH:mm`, for lists; empty string when `v` is not a date. */
export function formatDateTime(v: DateInput): string {
  const d = toDate(v)
  return d ? `${formatDate(d)} ${formatTime(d)}` : ''
}

/** `dd/MM/yyyy HH:mm:ss`, for tooltips and detail places; empty string when `v` is not a date. */
export function formatDateTimeFull(v: DateInput): string {
  const d = toDate(v)
  return d ? `${formatDateTime(d)}:${two(d.getSeconds())}` : ''
}
