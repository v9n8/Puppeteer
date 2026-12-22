// "Pause notifications" (tray and Settings › Notifications). The backend owns the
// deadline and drops banners itself (src-tauri/src/commands/notifications/pause.rs);
// this file only shows it. Pure on purpose (no Tauri import), so node --test loads it.

/** Settings key of the deadline (Rust `PAUSED_UNTIL_KEY`), named in `settings:changed`. */
export const PAUSED_UNTIL_KEY = 'notifications_paused_until'

/** Presets the backend accepts, in menu order; `off` resumes. */
export const PAUSE_PRESETS = ['1h', '3h', 'morning'] as const
export type PausePreset = (typeof PAUSE_PRESETS)[number] | 'off'

/** Tray row ids: `tray:pause:<preset>`, routed by Rust (tray.rs `PAUSE_PREFIX`). */
export const PAUSE_ID_PREFIX = 'tray:pause:'

/** i18n key of each preset's label. */
export const PAUSE_PRESET_LABELS: Record<(typeof PAUSE_PRESETS)[number], string> = {
  '1h': 'tray.pause.oneHour',
  '3h': 'tray.pause.threeHours',
  morning: 'tray.pause.untilMorning',
}

/** The deadline while it is still ahead of `now`, else null (no pause, expired, junk). */
export function activePause(until: number, now: number): number | null {
  return Number.isFinite(until) && until > now ? until : null
}

/** The deadline as local `HH:MM`. */
export function pauseClock(until: number): string {
  const d = new Date(until)
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`
}

/** While paused, how often the UI re-checks the deadline against the backend. */
export const PAUSE_RECHECK_MS = 30_000

export interface PauseTracker {
  /** Take a deadline from the backend (0 = not paused). */
  set(value: number): void
  /** Re-check now: on a tick, a window focus or the page showing again. */
  check(): void
}

/**
 * Follows the backend's deadline on the wall clock, not on a relative timer: a
 * `setTimeout` to the deadline runs late after the machine sleeps and early after
 * the clock is set back, while the backend compares `Date.now()` on every banner.
 * While paused a coarse interval drops the pause once the wall clock passes the
 * deadline and asks the backend again (`reload`); it stops once the pause ends.
 * Timers are read from `globalThis` at call time so tests can fake them.
 */
export function createPauseTracker(onChange: (until: number) => void, reload: () => void): PauseTracker {
  let until = 0
  let timer: ReturnType<typeof setInterval> | null = null

  function set(value: number) {
    until = activePause(value, Date.now()) ?? 0
    onChange(until)
    if (until && !timer) {
      timer = globalThis.setInterval(check, PAUSE_RECHECK_MS)
    } else if (!until && timer) {
      globalThis.clearInterval(timer)
      timer = null
    }
  }

  function check() {
    if (!until) return
    if (activePause(until, Date.now()) === null) set(0)
    reload()
  }

  return { set, check }
}

type Translate = (key: string, named?: Record<string, unknown>) => string

type PauseTrayItem =
  | { kind: 'item'; id: string; label: string }
  | { kind: 'header'; label: string }
  | { kind: 'submenu'; label: string; items: PauseTrayItem[] }
  | { kind: 'separator' }

/**
 * The tray's "Pause notifications" submenu: the presets, or while paused the
 * deadline and Resume. `until` is the active deadline (`activePause`) or null.
 */
export function pauseTrayItems(until: number | null, t: Translate): PauseTrayItem[] {
  const items: PauseTrayItem[] =
    until === null
      ? PAUSE_PRESETS.map((p) => ({ kind: 'item', id: `${PAUSE_ID_PREFIX}${p}`, label: t(PAUSE_PRESET_LABELS[p]) }))
      : [
          { kind: 'header', label: t('tray.pause.pausedUntil', { time: pauseClock(until) }) },
          { kind: 'item', id: `${PAUSE_ID_PREFIX}off`, label: t('tray.pause.resume') },
        ]
  return [{ kind: 'separator' }, { kind: 'submenu', label: t('tray.pause.title'), items }]
}
