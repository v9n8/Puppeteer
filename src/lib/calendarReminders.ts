// Pure timing rules of the calendar reminders (components/CalendarReminder.vue only
// wires timers, wake checks, fetches and the native notification). Kept free of Vue /
// Tauri so every rule is a node test.
//
// - A timed event is reminded once when its lead window opens, or at once when the
//   scheduler first sees it inside that window or in progress (the app just opened,
//   the machine just woke, the event just appeared), while more than a minute is left.
// - An all-day event is reminded at 09:00 local time of its first day, or at once later
//   that day; never after it.
// - Events the user declined are never reminded.
import { parseEventTime } from './calendar.ts'

export const REMINDER_ENABLED_SETTING = 'calendar.reminder_enabled'
export const REMINDER_LEAD_SETTING = 'calendar.reminder_lead_minutes'
export const REMIND_ALL_DAY_SETTING = 'calendar.remind_all_day'
/** '1' while the last calendar reminder could not be shown (machine state, set by the scheduler). */
export const REMINDER_BLOCKED_SETTING = 'calendar.reminder_blocked'
/** The old per-window storage, moved to the app settings once. */
export const LEGACY_ENABLED_KEY = 'puppeteer.calendar.reminderEnabled'
export const LEGACY_LEAD_KEY = 'puppeteer.calendar.reminderLeadMin'
/** The macOS System Settings pane where notifications are allowed per app. */
export const MACOS_NOTIFICATION_SETTINGS_URL = 'x-apple.systempreferences:com.apple.preference.notifications'

export const REMINDER_LEADS = [5, 10, 15, 30, 60] as const
export const DEFAULT_LEAD = 10
export const ALL_DAY_HOUR = 9
export const SNOOZE_MS = 5 * 60_000
/** Longest timer: after a sleep the wall clock is read again within a minute. */
export const TICK_MS = 60_000
/** Re-pull the reminder window this often (and after a sleep at least this long). */
export const FETCH_INTERVAL_MS = 15 * 60_000
/** A running event with this little left is not reminded any more. */
const LAST_MINUTE_MS = 60_000

type ReminderSettingKey =
  | typeof REMINDER_ENABLED_SETTING
  | typeof REMINDER_LEAD_SETTING
  | typeof REMIND_ALL_DAY_SETTING
  | typeof REMINDER_BLOCKED_SETTING
/** The app settings as far as reminders read them (the store's `AppSettings` fits). */
export type ReminderSettingsRaw = Partial<Record<ReminderSettingKey, string>>

export interface ReminderSettings {
  enabled: boolean
  leadMin: number
  allDay: boolean
}

function isLead(n: number): boolean {
  return (REMINDER_LEADS as readonly number[]).includes(n)
}

/** '' / missing = on / 10 / on; '0' = off; a lead outside REMINDER_LEADS reads as 10. */
export function readReminderSettings(raw: ReminderSettingsRaw | null | undefined): ReminderSettings {
  const lead = Number(raw?.[REMINDER_LEAD_SETTING] || DEFAULT_LEAD)
  return {
    enabled: raw?.[REMINDER_ENABLED_SETTING] !== '0',
    leadMin: isLead(lead) ? lead : DEFAULT_LEAD,
    allDay: raw?.[REMIND_ALL_DAY_SETTING] !== '0',
  }
}

/**
 * The writes of the one-time move from localStorage; {} = nothing to write. A key the
 * app settings already hold wins over the old value, so a choice made since stays.
 */
export function legacyReminderWrites(
  current: ReminderSettingsRaw | null | undefined,
  legacy: { enabled: string | null; lead: string | null },
): ReminderSettingsRaw {
  const writes: ReminderSettingsRaw = {}
  if (!current?.[REMINDER_ENABLED_SETTING] && legacy.enabled !== null) {
    writes[REMINDER_ENABLED_SETTING] = legacy.enabled === '0' ? '0' : '1'
  }
  if (!current?.[REMINDER_LEAD_SETTING] && legacy.lead !== null) {
    const lead = Number(legacy.lead)
    writes[REMINDER_LEAD_SETTING] = String(isLead(lead) ? lead : DEFAULT_LEAD)
  }
  return writes
}

/** The OS permission is asked only when a reminder can follow. */
export function shouldAskPermission(accountCount: number, enabled: boolean): boolean {
  return accountCount > 0 && enabled
}

/** One reminder per occurrence: a recurring event's instances and a moved start get their own. */
export function reminderKey(ev: { id: string; start: string }): string {
  return `${ev.id}|${ev.start}`
}

export interface ReminderEvent {
  id: string
  start: string
  end: string
  all_day: boolean
  /** The user's own answer as a guest; null when the event has no guests. */
  self_response: string | null
}
export type ReminderKind = 'upcoming' | 'in_progress' | 'all_day'
export interface Snooze<E> {
  event: E
  at: number
}
export interface Due<E> {
  event: E
  kind: ReminderKind
  /** Whole minutes to the start (upcoming only, else 0). */
  minutesLeft: number
}
export interface ReminderPlan<E> {
  fireNow: Due<E>[]
  /** When the next reminder comes due; null = nothing pending. */
  nextAt: number | null
}

type Phase = { kind: ReminderKind; minutesLeft: number } | { waitUntil: number } | null

/** 09:00 of the all-day event's first day and the midnight that ends that day (local, DST-safe). */
function allDayWindow(ev: ReminderEvent): { from: number; until: number } {
  const s = parseEventTime(ev).start
  return {
    from: new Date(s.getFullYear(), s.getMonth(), s.getDate(), ALL_DAY_HOUR).getTime(),
    until: new Date(s.getFullYear(), s.getMonth(), s.getDate() + 1).getTime(),
  }
}

function timedPhase(ev: ReminderEvent, leadMs: number, now: number): Phase {
  const { start, end } = parseEventTime(ev)
  const s = start.getTime()
  if (now < s - leadMs) return { waitUntil: s - leadMs }
  if (now < s) return { kind: 'upcoming', minutesLeft: Math.max(0, Math.round((s - now) / 60_000)) }
  if (now < end.getTime() - LAST_MINUTE_MS) return { kind: 'in_progress', minutesLeft: 0 }
  return null
}

function phase(ev: ReminderEvent, settings: ReminderSettings, now: number): Phase {
  if (!ev.all_day) return timedPhase(ev, settings.leadMin * 60_000, now)
  if (!settings.allDay) return null
  const { from, until } = allDayWindow(ev)
  if (now < from) return { waitUntil: from }
  if (now < until) return { kind: 'all_day', minutesLeft: 0 }
  return null
}

/** A snooze says the text of the moment it fires; the lead and the 09:00 do not apply. */
function snoozePhase(ev: ReminderEvent, now: number): Phase {
  if (!ev.all_day) {
    const p = timedPhase(ev, 0, now)
    return p && 'waitUntil' in p ? { kind: 'upcoming', minutesLeft: Math.max(0, Math.round((p.waitUntil - now) / 60_000)) } : p
  }
  return now < allDayWindow(ev).until ? { kind: 'all_day', minutesLeft: 0 } : null
}

const isDeclined = (ev: ReminderEvent) => ev.self_response === 'declined'

/**
 * What to show now and when to look again. `notified` holds the keys already reminded
 * this session; a due snooze fires even so (the caller then drops snoozes with `at <= now`).
 */
export function planCalendarReminders<E extends ReminderEvent>(
  events: readonly E[],
  settings: ReminderSettings,
  notified: ReadonlySet<string>,
  snoozes: readonly Snooze<E>[],
  now: number,
): ReminderPlan<E> {
  if (!settings.enabled) return { fireNow: [], nextAt: null }
  const fireNow: Due<E>[] = []
  const firing = new Set<string>()
  let nextAt: number | null = null
  const wait = (at: number) => { if (nextAt === null || at < nextAt) nextAt = at }

  for (const ev of events) {
    const key = reminderKey(ev)
    if (isDeclined(ev) || notified.has(key) || firing.has(key)) continue
    const p = phase(ev, settings, now)
    if (!p) continue
    if ('waitUntil' in p) wait(p.waitUntil)
    else {
      firing.add(key)
      fireNow.push({ event: ev, ...p })
    }
  }
  for (const s of snoozes) {
    if (s.at > now) {
      wait(s.at)
      continue
    }
    const key = reminderKey(s.event)
    // "All-day events at 09:00" unticked silences their snoozes too, as reminders off does.
    if (isDeclined(s.event) || (s.event.all_day && !settings.allDay) || firing.has(key)) continue
    const p = snoozePhase(s.event, now)
    if (!p || 'waitUntil' in p) continue
    firing.add(key)
    fireNow.push({ event: s.event, ...p })
  }
  return { fireNow, nextAt }
}

/** One snooze per occurrence: pressing again moves it to 5 minutes from now. */
export function addSnooze<E extends ReminderEvent>(snoozes: readonly Snooze<E>[], event: E, now: number): Snooze<E>[] {
  const key = reminderKey(event)
  return [...snoozes.filter(s => reminderKey(s.event) !== key), { event, at: now + SNOOZE_MS }]
}

/** Delay of the next look: to `nextAt`, but never longer than a minute (wake check). */
export function nextTickDelay(nextAt: number | null, now: number): number {
  if (nextAt === null) return TICK_MS
  return Math.min(TICK_MS, Math.max(0, nextAt - now))
}

/** The window is old (or the machine slept long): pull it again. */
export function needsRefetch(lastAttemptAt: number, now: number): boolean {
  return now - lastAttemptAt >= FETCH_INTERVAL_MS
}

export interface ReminderWords {
  startsIn: (n: number) => string
  startingNow: string
  inProgress: (title: string) => string
  allDayTitle: (title: string) => string
  allDayBody: string
  noTitle: string
}

function hhmm(d: Date): string {
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

/** Title and body of the notification; the account label ends the body (several accounts). */
export function reminderText(
  due: Due<ReminderEvent & { title: string; account_label?: string | null }>,
  words: ReminderWords,
): { title: string; body: string } {
  const ev = due.event
  const name = ev.title || words.noTitle
  const at = hhmm(parseEventTime(ev).start)
  const account = ev.account_label ? ` · ${ev.account_label}` : ''
  if (due.kind === 'all_day') return { title: words.allDayTitle(name), body: `${words.allDayBody}${account}` }
  if (due.kind === 'in_progress') return { title: words.inProgress(name), body: `${at}${account}` }
  const when = due.minutesLeft > 0 ? words.startsIn(due.minutesLeft) : words.startingNow
  return { title: name, body: `${at} · ${when}${account}` }
}

/** `show_calendar_reminder` refused by the OS (its error starts with this code). */
export function isNotifyFailed(error: unknown): boolean {
  return String(error).startsWith('notify_failed')
}

/**
 * Next value of the blocked flag after a show attempt, or null = no write. `failure`
 * is null when the notification was shown; an error other than the OS refusal (outside
 * the shell, a lost bridge) says nothing about the OS and changes nothing.
 */
export function blockedFlagAfter(current: string | undefined, failure: { error: unknown } | null): string | null {
  const blocked = current === '1'
  if (failure === null) return blocked ? '' : null
  if (!isNotifyFailed(failure.error)) return null
  return blocked ? null : '1'
}
