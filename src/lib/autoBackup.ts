// Wire types and pure rules for Settings → Devices → Backup → Automatic backup. Mirrors
// `src-tauri/src/commands/settings_backup/auto.rs`.

export type AutoBackupInterval = 'daily' | 'weekly'

export interface AutoBackupError {
  /** One of `ERROR_CODES`; translated through `errorKey`. */
  code: string
  /** The OS's words (file name, error text), shown after the translated reason. */
  detail: string
}

export interface AutoBackupStatus {
  enabled: boolean
  dir: string | null
  interval: AutoBackupInterval
  keep: number
  hasPassword: boolean
  running: boolean
  lastAt: string | null
  lastSize: number | null
  lastWithSecrets: boolean | null
  lastError: AutoBackupError | null
  lastExportAt: string | null
  lastImportAt: string | null
}

/** `run_auto_backup_now`'s error while another run holds the lock. */
export const BUSY = 'auto_backup_busy'
export const MIN_KEEP = 1
export const MAX_KEEP = 100

const ERROR_CODES = ['folder_missing', 'no_permission', 'disk_full', 'file_in_use', 'no_folder', 'secret_store', 'other']

/** i18n key of a recorded failure; an unknown code (a newer backend) reads as `other`. */
export function errorKey(code: string) {
  return `autoBackup.errors.${ERROR_CODES.includes(code) ? code : 'other'}`
}

/** Whether `n` is a number of backups the backend accepts. */
export function keepInRange(n: number) {
  return Number.isInteger(n) && n >= MIN_KEEP && n <= MAX_KEEP
}

/** Why the two password fields cannot be saved yet, or `''` when they can. */
export function passwordError(password: string, confirm: string, min: number): '' | 'tooShort' | 'mismatch' {
  if ([...password].length < min) return 'tooShort'
  if (password !== confirm) return 'mismatch'
  return ''
}

/** Status re-read while a run may be going: right after a save that can start one, or while one runs. */
export const QUICK_REFRESH_MS = 2_000
/** Status re-read while the panel is open, to show what the hourly check did. */
export const SLOW_REFRESH_MS = 60_000

/** When to read the status again: soon while a run is going or `quickLeft` reads remain, else slowly. */
export function refreshDelay(running: boolean, quickLeft: number) {
  return running || quickLeft > 0 ? QUICK_REFRESH_MS : SLOW_REFRESH_MS
}

/** The switch turns on only once a folder is chosen. */
export function canEnable(status: Pick<AutoBackupStatus, 'dir'>) {
  return !!status.dir
}
