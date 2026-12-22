import { i18n } from '@/i18n/core'
import { formatDate } from './dateFormat.ts'
import { plainLines } from './markdownPlain.ts'

/** A note's one-line label: the first line with text, stripped of markdown noise (lib/markdownPlain). */
export function firstLine(text: string): string {
  return plainLines(text)[0] ?? ''
}

/** Compact "2h", "3d" style age of an item, falling back to a short date. */
export function relativeAge(iso: string): string {
  const t = i18n.global.t
  const diff = Date.now() - new Date(iso).getTime()
  const mins = Math.round(diff / 60000)
  if (mins < 1) return t('item.justNow')
  if (mins < 60) return t('item.minsAgo', { mins })
  const hours = Math.round(mins / 60)
  if (hours < 24) return t('item.hoursAgo', { hours })
  const days = Math.round(hours / 24)
  if (days < 30) return t('item.daysAgo', { days })
  return formatDate(iso)
}
