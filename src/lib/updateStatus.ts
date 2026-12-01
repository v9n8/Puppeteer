// What the Settings › About "Updates" card says and offers, as pure functions
// (tested in __tests__/updateStatus.test.mjs). The state itself lives in
// composables/useUpdateCheck, shared with the corner toast.

export type UpdateStatus = 'idle' | 'checking' | 'up_to_date' | 'available' | 'unsupported' | 'error'

/** The `check_update` command's answer. */
export type UpdateCheckResult =
  | { status: 'unsupported' | 'up_to_date' }
  | { status: 'available'; version: string; current_version: string }

export interface UpdateState {
  status: UpdateStatus
  /** The release on offer; set while `status` is `available`. */
  version: string | null
  error: string | null
}

/** The state a finished check leaves: its answer, or the error it threw. */
export function updateStatusFrom(outcome: UpdateCheckResult | { error: unknown }): UpdateState {
  if ('error' in outcome) return { status: 'error', version: null, error: String(outcome.error) }
  if (outcome.status === 'available') return { status: 'available', version: outcome.version, error: null }
  return { status: outcome.status, version: null, error: null }
}

/** The Check button after the last-check time, always shown; `checking` and `off` are its disabled forms. */
export type CheckAction = 'off' | 'check' | 'checking'
/** The Update button beside the result; `installing` is its disabled form. */
export type InstallAction = 'none' | 'install' | 'installing'

export interface UpdateLineInput extends UpdateState {
  /** `app.auto_update` is on. */
  enabled: boolean
  installing: boolean
  /** Epoch ms of the last finished check, or null before the first. */
  lastCheckedAt: number | null
}

type Translate = (key: string, params?: Record<string, string>) => string

export interface UpdateLine {
  /** Always shown: the time of the last finished check, or that there was none. */
  lastChecked: string
  /** What the last check found; null while there is nothing to say (not checked yet, checking). */
  text: string | null
  check: CheckAction
  install: InstallAction
}

export function updateLine(s: UpdateLineInput, t: Translate, formatTime: (ms: number) => string): UpdateLine {
  const lastChecked = t('update.card.lastChecked', {
    time: s.lastCheckedAt === null ? t('update.card.never') : formatTime(s.lastCheckedAt),
  })
  const base = { lastChecked, check: 'check', install: 'none' } as const
  // Switched off, the backend refuses the check; an unsupported build may check
  // again, it only gets the same answer.
  if (!s.enabled) return { ...base, text: t('update.card.disabled'), check: 'off' }
  if (s.status === 'unsupported') return { ...base, text: t('update.card.unsupported') }
  switch (s.status) {
    case 'checking':
      return { ...base, text: null, check: 'checking' }
    case 'up_to_date':
      return { ...base, text: t('update.card.upToDate') }
    case 'available':
      return {
        ...base,
        text: t('update.available', { version: s.version ?? '' }),
        install: s.installing ? 'installing' : 'install',
      }
    case 'error':
      return { ...base, text: t('update.card.error', { error: s.error ?? '' }) }
    default:
      return { ...base, text: null }
  }
}
