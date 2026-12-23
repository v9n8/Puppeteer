// When and with what text a note's deadline is reminded. The scheduler
// (components/NoteReminder.vue) asks the backend for the notes with a deadline, plans
// with these functions, and hands each due one to `note_reminder_fire`. Kept free of
// Vue / Tauri / `@/` imports so `node --test` can load it.
import {
  deadlineLabel,
  deadlinePassedAt,
  isValidHm,
  isValidYmd,
  type DeadlineWords,
  type NoteKind,
  type NoteStatus,
} from './noteWork.ts'

/** The app setting holding the lead: the minutes as a decimal string, or `off`. */
export const REMINDER_LEAD_SETTING = 'notes.reminder_lead_minutes'
/** The lead times the Notes screen offers, in minutes. */
export const REMINDER_LEADS = [0, 5, 15, 30, 60, 1440] as const
export type ReminderLead = (typeof REMINDER_LEADS)[number]
export const DEFAULT_LEAD: ReminderLead = 15
/** A date-only deadline is reminded at this hour of its day, whatever the lead. */
export const DATE_ONLY_HOUR = 9
/** The longest single wait, so a missed change is caught within 15 minutes (NFR-4). */
export const MAX_TIMER_MS: number = 15 * 60 * 1000

/** What a reminder is of: a note, or a secret note's public deadline reminder (listed while the vault is locked). */
export type ReminderKind = NoteKind | 'secret_public'

/** A note with a deadline as the backend lists it (`note_reminders_list`). */
export interface ReminderSource {
  kind: ReminderKind
  /** The note's id; for `secret_public` an opaque handle (the vault resolves it after unlock). */
  id: string
  /** Regular note: its title or first line. Secret note: always null. */
  title: string | null
  due_date: string
  due_time: string | null
  status: NoteStatus | null
  /** Already reminded for this exact deadline. */
  reminded: boolean
}

/** The stored value meaning "no note reminder at all" (also written by the upgrade migration and a backup import). */
export const REMINDER_OFF = 'off'
export type ReminderLeadSetting = ReminderLead | typeof REMINDER_OFF
/** The popover's choices in order: Off first, then the leads. */
export const REMINDER_LEAD_CHOICES = [REMINDER_OFF, ...REMINDER_LEADS] as const

/**
 * The stored setting (`notes.reminder_lead_minutes`, a string) as a lead or Off: `off` (trimmed,
 * exact case) is Off, an offered lead is itself, anything else 15. The only reader of the setting,
 * so code that plans with minutes never takes Off for a number.
 */
export function parseLeadSetting(raw: unknown): ReminderLead | typeof REMINDER_OFF {
  if (typeof raw === 'string' && raw.trim() === REMINDER_OFF) return REMINDER_OFF
  const n = typeof raw === 'number' ? raw : typeof raw === 'string' && /^\d+$/.test(raw.trim()) ? Number(raw) : NaN
  return REMINDER_LEADS.find((lead) => lead === n) ?? DEFAULT_LEAD
}

/** i18n keys of a choice: `full` for the button's text / aria-label / title, `short` for a radio and the narrow button. */
export function leadLabelKeys(setting: ReminderLeadSetting): { full: string; short: string } {
  const id = setting === REMINDER_OFF ? 'off' : `l${setting}`
  return { full: `noteReminders.button.${id}`, short: `noteReminders.leads.${id}` }
}

/** Whether the scheduler runs: the settings were read (a stored Off must not fire while they load) and the lead is not Off. */
export function shouldRunReminders(loaded: boolean, raw: unknown): boolean {
  return loaded && parseLeadSetting(raw) !== REMINDER_OFF
}

/** Timed: the deadline minus `lead` minutes (wall clock). Date-only: 09:00 that day. */
export function reminderFireAt(dueDate: string, dueTime: string | null, lead: number): Date {
  if (!isValidYmd(dueDate) || (dueTime !== null && !isValidHm(dueTime))) return new Date(NaN)
  const [y, mo, d] = dueDate.split('-').map(Number)
  if (!dueTime) return new Date(y, mo - 1, d, DATE_ONLY_HOUR, 0)
  const [h, min] = dueTime.split(':').map(Number)
  return new Date(y, mo - 1, d, h, min - lead)
}

export interface ReminderPlan {
  /** Due now: reminder time reached and the deadline not passed yet. */
  fireNow: ReminderSource[]
  /** The next reminder time still ahead, if any. */
  nextAt: Date | null
}

// A timer never fires exactly on time, and with lead 0 on a timed deadline the reminder time
// IS the moment the deadline passes: only then does the deadline's own minute still count as
// "not passed". With any other lead a passed deadline is skipped at once.
const DEADLINE_GRACE_MS = 60 * 1000

/**
 * Which notes to remind now and when to look again. Done and already-reminded notes are
 * skipped; a reminder time that passed while the app was closed fires at once unless the
 * deadline has passed too (then it is dropped). Nothing at all while `enabled` is false.
 */
export function planReminders(sources: ReminderSource[], lead: number, now: Date, enabled: boolean): ReminderPlan {
  const plan: ReminderPlan = { fireNow: [], nextAt: null }
  if (!enabled) return plan
  const t = now.getTime()
  for (const s of sources) {
    if (s.status === 'done' || s.reminded) continue
    const fireAt = reminderFireAt(s.due_date, s.due_time, lead).getTime()
    if (Number.isNaN(fireAt)) continue
    if (fireAt > t) {
      if (!plan.nextAt || fireAt < plan.nextAt.getTime()) plan.nextAt = new Date(fireAt)
    } else {
      const grace = lead === 0 && s.due_time ? DEADLINE_GRACE_MS : 0
      if (t < deadlinePassedAt(s.due_date, s.due_time).getTime() + grace) plan.fireNow.push(s)
    }
  }
  return plan
}

export interface ReminderWords extends DeadlineWords {
  noteDue: string
  secretNoteDue: string
}

/**
 * The labels of a reminder: the fixed title of its kind ("Note due" / "Secret note due", also for a
 * public deadline reminder) and the deadline label. Never note text: the backend builds the body from
 * the stored note (its title and this deadline for a regular note, the deadline alone for a secret one).
 */
export function reminderText(s: ReminderSource, words: ReminderWords, now: Date): { heading: string; deadline: string } {
  const heading = s.kind === 'note' ? words.noteDue : words.secretNoteDue
  return { heading, deadline: deadlineLabel(s.due_date, s.due_time, now, words) }
}

/** How long to wait before planning again: until the next reminder, at most MAX_TIMER_MS. */
export function nextTimerDelay(plan: ReminderPlan, now: Date): number {
  if (!plan.nextAt) return MAX_TIMER_MS
  return Math.max(0, Math.min(plan.nextAt.getTime() - now.getTime(), MAX_TIMER_MS))
}
