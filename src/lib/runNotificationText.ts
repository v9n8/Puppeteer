// Desktop OS notifications about runs (HD-09), and about a schedule that could
// not start one: which kind a finished turn raises, which `desktop_notify`
// switch governs it, and the translated title / body. PermissionNotifier
// decides when to notify; this only names things.

import { allows, type DesktopNotify, type DesktopNotifyKind } from './desktopNotify.ts'
import { brokerTitle, isBrokerRequest, type BrokerPromptInfo } from './brokerCommand.ts'
import { engineLabel } from './skillRows.ts'
import { backendErrorText } from './backendError.ts'

/**
 * `schedule`: a schedule came due but could not start its session (no run yet).
 * `schedule_blocked`: a schedule skipped twice in a row because its last session is still open.
 */
export type RunNotificationKind = 'needs_you' | 'done' | 'failed' | 'stopped_quota' | 'stuck' | 'schedule' | 'schedule_blocked'

/** `runs.end_reason` of a session the quota stop ended (backend `quota_stop::END_REASON`). */
export const QUOTA_END_REASON = 'quota'

export type Translate = (key: string, params?: Record<string, unknown>) => string

/**
 * The notification a finished turn raises, or null. A session the user
 * stopped raises none; one the quota stop ended is told apart by its
 * `end_reason`.
 */
export function finishedRunKind(status: string, endReason?: string | null): RunNotificationKind | null {
  if (status === 'done') return 'done'
  if (status === 'failed') return 'failed'
  if (status === 'cancelled' && endReason === QUOTA_END_REASON) return 'stopped_quota'
  return null
}

/** The switch that governs `kind`: a quota stop counts as "Failed or stopped", a blocked schedule as "Schedules". */
export function notifySwitch(kind: RunNotificationKind): DesktopNotifyKind {
  if (kind === 'stopped_quota') return 'failed'
  return kind === 'schedule_blocked' ? 'schedule' : kind
}

/** Whether the user's switches let `kind` notify. */
export function allowsRunNotification(settings: DesktopNotify, kind: RunNotificationKind): boolean {
  return allows(settings, notifySwitch(kind))
}

/** Sound kind the notification commands map to a macOS sound (backend `sound_for`). */
export type NotificationSound = 'needs_you' | 'done' | 'silent'

/**
 * The sound of a `kind` notification: a waiting permission / question sounds
 * different from everything else, and the "Sound" switch off silences them all.
 */
export function notificationSound(settings: DesktopNotify, kind: RunNotificationKind): NotificationSound {
  if (!allows(settings, 'sound')) return 'silent'
  return kind === 'needs_you' ? 'needs_you' : 'done'
}

/** The parts of a permission request the text reads. */
export interface NotificationRequest {
  tool_name: string
  tool_input?: unknown
  title?: string | null
  display_name?: string | null
  once_only?: boolean
  broker?: BrokerPromptInfo | null
}

export interface RunNotificationInput {
  kind: RunNotificationKind
  /** The run's engine id ('claude' | 'codex'); unknown → no engine named. */
  engine?: string | null
  project: string
  /** The session title, shown as the body of a finished turn. */
  title?: string | null
  /** Why a limit stopped the turn (`run:done.reason`, from the backend). */
  reason?: string | null
  /** needs_you: the waiting request. */
  request?: NotificationRequest | null
  /** needs_you: a reminder for a request that has waited a long time. */
  reminder?: boolean
  /** needs_you: the request is a side chat's; `session` names its main session. */
  sideChat?: { session: string } | null
  /** stuck: the watchdog notice kind ('unresponsive' | 'not_started'). */
  alert?: string | null
  /** schedule / schedule_blocked: the schedule's name (the title has no project); schedule: `reason` is why it did not start (`last_message`). */
  schedule?: string | null
  /** schedule: this failure switched the schedule off (`schedule:failed.paused`). */
  paused?: boolean
  t: Translate
}

function engineName(engine: string | null | undefined, t: Translate): string {
  return engine?.trim() ? engineLabel(engine.trim()) : t('runNotify.someEngine')
}

function requestText(req: NotificationRequest | null | undefined, engine: string, t: Translate): string {
  if (!req) return ''
  if (req.tool_name === 'AskUserQuestion') return t('runNotify.body.question', { engine })
  if (req.tool_name === 'ExitPlanMode') return t('runNotify.body.planReady', { engine })
  // A broker prompt names its action rather than the raw command.
  if (isBrokerRequest(req)) return brokerTitle(req, t)
  // The bridge's own sentence for the request, when it sent one.
  return req.title || req.display_name || t('runNotify.body.wantsToRun', { tool: req.tool_name })
}

/** Title and body of a run notification, in the app's language. */
export function runNotificationText(input: RunNotificationInput): { title: string; body: string } {
  const { kind, project, t } = input
  const engine = engineName(input.engine, t)
  const sessionTitle = input.title?.trim() || ''
  switch (kind) {
    case 'needs_you': {
      const body = requestText(input.request, engine, t)
      const side = input.sideChat
      if (side) {
        const key = input.reminder ? 'runNotify.title.sideChatStillWaiting' : 'runNotify.title.sideChatNeedsYou'
        return { title: t(key, { session: side.session }), body }
      }
      return { title: t(input.reminder ? 'runNotify.title.stillWaiting' : 'runNotify.title.needsYou', { project }), body }
    }
    case 'stuck':
      return {
        title: t('runNotify.title.stuck', { project }),
        body: t(input.alert === 'not_started' ? 'runNotify.body.notStarted' : 'runNotify.body.unresponsive', { engine }),
      }
    case 'schedule': {
      const reason = input.reason?.trim()
      return {
        title: t(input.paused ? 'runNotify.title.schedulePaused' : 'runNotify.title.scheduleFailed', { name: input.schedule?.trim() ?? '' }),
        body: reason ? backendErrorText(reason, t) : t('runNotify.body.scheduleFailed'),
      }
    }
    case 'schedule_blocked':
      return {
        title: t('runNotify.title.scheduleBlocked', { name: input.schedule?.trim() ?? '' }),
        body: t('runNotify.body.scheduleBlocked'),
      }
    case 'stopped_quota':
      // No %: the figure stays in the session's log.
      return { title: t('runNotify.title.stopped', { project }), body: t('runNotify.body.stoppedQuota') }
    case 'done':
    case 'failed': {
      const reason = input.reason?.trim()
      if (reason) return { title: t('runNotify.title.stopped', { project }), body: reason }
      return {
        title: t(kind === 'done' ? 'runNotify.title.done' : 'runNotify.title.failed', { project }),
        body: sessionTitle || t(kind === 'done' ? 'runNotify.body.done' : 'runNotify.body.failed', { engine }),
      }
    }
  }
}
