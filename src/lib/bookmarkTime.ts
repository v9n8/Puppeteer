// When a bookmark was placed, for the Bookmarks menu: "10:41 · today", "09:12 ·
// yesterday" or "09:12 · Nov 12". Pure (no Vue / Tauri imports) so it can be
// unit-tested with `node --test`. Local time of the machine, like the History list.

import { formatDate } from './dateFormat.ts'

export interface BookmarkWhen {
  /** 24-hour `HH:mm`. */
  time: string
  day: 'today' | 'yesterday' | 'date'
  /** `dd/MM/yyyy`, only when `day` is `'date'`. */
  date?: string
}

const two = (n: number) => String(n).padStart(2, '0')
const dayIndex = (d: Date) => Math.floor(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate()) / 86_400_000)

/** `null` when `createdAt` is not a date. */
export function bookmarkWhen(createdAt: string, now: Date): BookmarkWhen | null {
  const at = new Date(createdAt)
  if (Number.isNaN(at.getTime())) return null
  const time = `${two(at.getHours())}:${two(at.getMinutes())}`
  const ago = dayIndex(now) - dayIndex(at)
  if (ago === 0) return { time, day: 'today' }
  if (ago === 1) return { time, day: 'yesterday' }
  return { time, day: 'date', date: formatDate(at) }
}
