// Typed date and time fields: live masks, parsing, commit rules.
// Pure: no Vue, Tauri or `@/` imports, so `node --test` can load it.

/** vi types day first, en types ISO; the stored value is always `YYYY-MM-DD`. */
export type DateFieldFormat = 'dmy' | 'ymd'

export const DATE_PATTERNS: Record<DateFieldFormat, string> = { dmy: 'DD/MM/YYYY', ymd: 'YYYY-MM-DD' }

const LAYOUT: Record<DateFieldFormat, { separator: string; cuts: [number, number] }> = {
  dmy: { separator: '/', cuts: [2, 4] },
  ymd: { separator: '-', cuts: [4, 6] },
}

const SHAPE: Record<DateFieldFormat, RegExp> = {
  dmy: /^(\d{2})\/(\d{2})\/(\d{4})$/,
  ymd: /^(\d{4})-(\d{2})-(\d{2})$/,
}

const two = (n: number) => String(n).padStart(2, '0')

export function dateFieldFormat(locale: string): DateFieldFormat {
  return locale === 'vi' ? 'dmy' : 'ymd'
}

export function dateSeparator(fmt: DateFieldFormat): string {
  return LAYOUT[fmt].separator
}

/** Digits only; the separator follows each complete part (`25122026` → `25/12/2026`). */
export function maskDate(raw: string, fmt: DateFieldFormat): string {
  const digits = raw.replace(/\D/g, '').slice(0, 8)
  const { separator, cuts: [a, b] } = LAYOUT[fmt]
  let out = digits.slice(0, a)
  if (digits.length >= a) out += separator + digits.slice(a, b)
  if (digits.length >= b) out += separator + digits.slice(b)
  return out
}

/** Backspace at the end: an auto-inserted separator goes with the character before it. */
export function backspaceMasked(text: string, separator: string): string {
  return text.endsWith(separator) ? text.slice(0, -1 - separator.length) : text.slice(0, -1)
}

function isRealDate(y: number, m: number, d: number): boolean {
  const date = new Date(2000, 0, 1)
  date.setFullYear(y, m - 1, d)
  return y > 0 && date.getFullYear() === y && date.getMonth() === m - 1 && date.getDate() === d
}

/** A complete, real date in the field's format → `YYYY-MM-DD`; anything else → null. */
export function parseDateInput(text: string, fmt: DateFieldFormat): string | null {
  const m = SHAPE[fmt].exec(text.trim())
  if (!m) return null
  const [y, mo, d] = fmt === 'dmy' ? [m[3], m[2], m[1]] : [m[1], m[2], m[3]]
  return isRealDate(Number(y), Number(mo), Number(d)) ? `${y}-${mo}-${d}` : null
}

/** `YYYY-MM-DD` → the field's text; '' for an empty or malformed value. */
export function formatDateInput(ymd: string, fmt: DateFieldFormat): string {
  const m = SHAPE.ymd.exec(ymd)
  if (!m) return ''
  return fmt === 'dmy' ? `${m[3]}/${m[2]}/${m[1]}` : ymd
}

/** Inclusive bounds; `YYYY-MM-DD` strings compare in date order. */
export function inYmdRange(ymd: string, min?: string, max?: string): boolean {
  return (!min || ymd >= min) && (!max || ymd <= max)
}

/** The nearest date inside the inclusive bounds: keyboard moves stop at min / max. */
export function clampYmd(ymd: string, min?: string, max?: string): string {
  if (min && ymd < min) return min
  if (max && ymd > max) return max
  return ymd
}

/** Digits only; `:` after two hour digits; a first digit 3–9 is a one-digit hour (`9` → `09:`). */
export function maskTime(raw: string): string {
  let digits = raw.replace(/\D/g, '')
  if (digits && Number(digits[0]) > 2) digits = `0${digits}`
  digits = digits.slice(0, 4)
  if (digits.length > 2) return `${digits.slice(0, 2)}:${digits.slice(2)}`
  return digits.length === 2 ? `${digits}:` : digits
}

/** The masked text on blur / Enter: `20` → `20:00`, `09:` → `09:00`, '' → ''; out of range → not ok. */
export function commitTime(text: string): { ok: true; value: string } | { ok: false } {
  const typed = text.trim()
  if (!typed) return { ok: true, value: '' }
  const m = /^(\d{1,2}):?(\d{0,2})$/.exec(typed)
  if (!m) return { ok: false }
  const h = Number(m[1])
  const min = Number(m[2] || 0)
  if (h > 23 || min > 59) return { ok: false }
  return { ok: true, value: `${two(h)}:${two(min)}` }
}
