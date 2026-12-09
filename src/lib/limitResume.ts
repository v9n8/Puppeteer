// Continue when the quota resets (TR-06): what the session's quota notice and
// the composer chip show. The reset time is the one the app detected for the
// run (`get_limit_resume`, src-tauri/src/runs/limit_resume.rs); the UI never
// sends a time of its own.

export interface LimitResumeInfo {
  /** Armed: the run continues by itself at this time (ISO UTC). */
  resume_at: string | null
  /** The detected reset the notice may offer, armed or not. */
  reset_at: string | null
}

export type NoticeChoice = 'armed' | 'offer' | 'none'

/** Armed → "Will continue at"; a known reset → "Continue at"; else Close only. */
export function noticeChoice(info: LimitResumeInfo | null | undefined): NoticeChoice {
  if (info?.resume_at) return 'armed'
  if (info?.reset_at) return 'offer'
  return 'none'
}

/**
 * Whether a turn end opens the quota notice: a finished or stopped turn that
 * left the account over its block tier (as before), or any end, a failed one
 * included, the plan quota blocked with a known reset (a Claude rejection
 * ends the run `failed`).
 */
export function shouldNoticeQuota(status: string, budgetOver: boolean, info: LimitResumeInfo | null | undefined): boolean {
  const ended = status === 'done' || status === 'cancelled'
  if (ended && budgetOver) return true
  return (ended || status === 'failed') && noticeChoice(info) !== 'none'
}

/**
 * Local HH:MM of an ISO instant, with the date (in `locale`'s own form) when
 * it is not today: a weekly reset days away must not read as today. '' when
 * it does not parse.
 */
export function timeLabel(iso: string | null | undefined, locale?: string, now: Date = new Date()): string {
  const at = iso ? new Date(iso) : null
  if (!at || Number.isNaN(at.getTime())) return ''
  const time = { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' } as const
  if (at.toDateString() === now.toDateString()) return at.toLocaleTimeString(locale, time)
  return at.toLocaleString(locale, { ...time, day: 'numeric', month: 'short' })
}
