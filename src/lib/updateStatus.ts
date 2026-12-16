// The backend's update state (`update:state`, `get_update_state` and every update
// command answer with it) and what the Settings › About "Updates" card says and
// offers for it, as pure functions (tested in __tests__/updateStatus.test.mjs).
// The state lives in the backend; composables/useUpdateCheck mirrors it per
// window, shared with the update dialog (components/UpdateDialog.vue).
import type { ReleaseNote } from './whatsNew.ts'

/** Event the backend emits to every window on each state change. */
export const UPDATE_STATE_EVENT = 'update:state'

export type UpdateErrorStage = 'download' | 'signature' | 'install' | 'installer_launch'

/** Structured notes of the offered release (`puppeteer_notes` of latest.json), same shape as a releases.json entry. */
export interface UpdateNotes {
  date: string
  items: ReleaseNote[]
}

export type UpdatePhase =
  | { phase: 'idle' | 'unsupported' | 'up_to_date' }
  | { phase: 'available'; version: string; current_version: string; notes?: UpdateNotes | null; skipped: boolean }
  | { phase: 'downloading'; version: string; received: number; total: number | null }
  /** Windows only: verified bytes staged, installer not run. */
  | { phase: 'downloaded'; version: string }
  | { phase: 'installing'; version: string }
  /** macOS and Linux only: written to disk, the running app is still the old one. */
  | { phase: 'installed_pending_restart'; version: string }
  | { phase: 'error'; version: string | null; stage: UpdateErrorStage; message: string; staged: boolean }

/** One snapshot; `seq` rises with every change so a window can drop a stale one. */
export type UpdateState = { seq: number } & UpdatePhase

/** Before the first answer: below the backend's first `seq` (0), so that one is taken. */
export const INITIAL_STATE: UpdateState = { seq: -1, phase: 'idle' }

const PHASES_WITH_VERSION = ['available', 'downloading', 'downloaded', 'installing', 'installed_pending_restart']
const PHASES = ['idle', 'unsupported', 'up_to_date', 'error', ...PHASES_WITH_VERSION]

/** A payload from the backend as a state, or null when it is not one (an older or newer backend). */
export function parseUpdateState(raw: unknown): UpdateState | null {
  if (typeof raw !== 'object' || raw === null) return null
  const o = raw as Record<string, unknown>
  if (typeof o.seq !== 'number' || typeof o.phase !== 'string' || !PHASES.includes(o.phase)) return null
  if (PHASES_WITH_VERSION.includes(o.phase) && typeof o.version !== 'string') return null
  if (o.phase === 'error' && typeof o.stage !== 'string') return null
  return o as unknown as UpdateState
}

/** The phases in which the backend is working: nothing may be started again. */
export function isBusyPhase(s: UpdateState): boolean {
  return s.phase === 'downloading' || s.phase === 'installing'
}

/** Whole percent of a download, or null while the size is unknown. */
export function downloadPercent(received: number, total: number | null): number | null {
  if (total === null || total <= 0) return null
  return Math.min(100, Math.max(0, Math.floor((received / total) * 100)))
}

type Translate = (key: string, params?: Record<string, string | number>) => string

/** Codes the backend refuses a command with; each has a sentence in `update.errorCode`. */
const ERROR_CODES = ['update_in_progress', 'update_bad_version', 'update_not_staged', 'update_not_installed'] as const

function errorCode(message: string): (typeof ERROR_CODES)[number] | null {
  // Not a substring match on the bare name: a longer unknown code must stay raw.
  return ERROR_CODES.find((c) => new RegExp(`(?<![A-Za-z0-9_])${c}(?![A-Za-z0-9_])`).test(message)) ?? null
}

/** The refusal is another update step already running: its state arrives by event, nothing to tell the user. */
export function isUpdateInProgress(message: string): boolean {
  return errorCode(message) === 'update_in_progress'
}

/** An error text for the user: a known backend code as its sentence, anything else as it came. */
export function describeUpdateError(message: string, t: Translate): string {
  const code = errorCode(message)
  return code ? t(`update.errorCode.${code}`) : message
}

/**
 * What to tell the user when the answer of a start is "nothing to update" (the click-time
 * re-check found the offer gone, or the build unsupported): the dialog closes with it, so
 * a message must say why. Null for every other answer.
 */
export function startNotice(answer: UpdateState, version: string, t: Translate): string | null {
  if (answer.phase === 'up_to_date') return t('update.startNotice.upToDate', { version })
  if (answer.phase === 'unsupported') return t('update.startNotice.unsupported', { version })
  return null
}

/** What a phase says (card line, dialog title); null for the phases with nothing to say. */
export function phaseText(s: UpdateState, t: Translate): string | null {
  switch (s.phase) {
    case 'available':
      return t('update.available', { version: s.version })
    case 'downloading': {
      const percent = downloadPercent(s.received, s.total)
      return percent === null
        ? t('update.phase.downloading', { version: s.version })
        : t('update.phase.downloadingPct', { version: s.version, percent })
    }
    case 'downloaded':
      return t('update.phase.downloaded', { version: s.version })
    case 'installing':
      return t('update.phase.installing', { version: s.version })
    case 'installed_pending_restart':
      return t('update.phase.installed', { version: s.version })
    case 'error':
      return t(`update.phase.error.${s.stage}`, { message: describeUpdateError(s.message, t) })
    default:
      return null
  }
}

/** The Check button after the last-check time, always shown; `checking` and `off` are its disabled forms. */
export type CheckAction = 'off' | 'check' | 'checking'
/** The button beside the result; `retry` follows an error. */
export type CardAction = 'none' | 'update' | 'install_reopen' | 'restart' | 'retry'

export interface UpdateLineInput {
  state: UpdateState
  /** `app.auto_update` is on. */
  enabled: boolean
  /** A `check_update` of this window is running. */
  checking: boolean
  /** The last `check_update` threw (offline, no manifest yet); cleared by the next that answers. */
  checkError: string | null
  /** A start / install / restart command of this window is running. */
  working: boolean
  /** Epoch ms of the last finished check of this window, or null before the first. */
  lastCheckedAt: number | null
}

export interface UpdateLine {
  /** Always shown: the time of the last finished check, or that there was none. */
  lastChecked: string
  /** What the state says; null while there is nothing to say. */
  text: string | null
  check: CheckAction
  action: CardAction
  /** The action's button is the disabled "working" form. */
  actionBusy: boolean
}

const ACTION_OF: Partial<Record<UpdatePhase['phase'], CardAction>> = {
  available: 'update',
  downloading: 'update',
  installing: 'update',
  downloaded: 'install_reopen',
  installed_pending_restart: 'restart',
  error: 'retry',
}

export function updateLine(s: UpdateLineInput, t: Translate, formatTime: (ms: number) => string): UpdateLine {
  const lastChecked = t('update.card.lastChecked', {
    time: s.lastCheckedAt === null ? t('update.card.never') : formatTime(s.lastCheckedAt),
  })
  const base = { lastChecked, check: s.checking ? 'checking' : 'check', action: 'none', actionBusy: false } as const
  // Switched off, the backend refuses the check; an unsupported build may check
  // again, it only gets the same answer.
  if (!s.enabled) return { ...base, text: t('update.card.disabled'), check: 'off' }
  const phase = s.state.phase
  if (phase === 'unsupported') return { ...base, text: t('update.card.unsupported') }
  if (phase === 'idle' || phase === 'up_to_date') {
    if (s.checkError !== null) return { ...base, text: t('update.card.error', { error: s.checkError }) }
    // Another window may have made the check; this one cannot say when.
    if (phase === 'up_to_date' && s.lastCheckedAt !== null) return { ...base, text: t('update.card.upToDate') }
    return { ...base, text: null }
  }
  return {
    ...base,
    text: phaseText(s.state, t),
    action: ACTION_OF[phase] ?? 'none',
    actionBusy: s.working || isBusyPhase(s.state),
  }
}
