// The AWS profile block of the backup import dialog: the backend's preview rows, which of them can be
// ticked, the names sent to `aws_profiles_apply`, and the i18n key of each state, reason and error code.

export type ProfileState = 'willAdd' | 'exists' | 'conflict' | 'refused'

export interface ProfileRow {
  name: string
  state: ProfileState
  reason?: string
  startUrl?: string
  ssoSession?: string
}

export interface ProfileFailure {
  code: string
  detail: string
}

export interface ProfilePreview {
  rows: ProfileRow[]
  failure?: ProfileFailure
}

export interface AddedProfile {
  name: string
  startUrl?: string
}

export interface ApplyResult {
  added: AddedProfile[]
  backupPath?: string
  failure?: ProfileFailure
}

const STATES: readonly string[] = ['willAdd', 'exists', 'conflict', 'refused']
const REASONS: readonly string[] = [
  'default', 'badName', 'badValue', 'authInDefault', 'sessionInUse', 'missingSession', 'duplicate', 'sessionDiffers',
]
const ERRORS: readonly string[] = [
  'file_in_use', 'no_permission', 'disk_full', 'changed', 'not_utf8', 'dangling_link', 'no_home',
  'read_not_utf8', 'read_no_permission', 'read_other',
]

/** Only a profile the file lacks can be added. */
export function isSelectable(row: ProfileRow) {
  return row.state === 'willAdd'
}

/** Every profile that can be added starts ticked. */
export function defaultTicks(rows: ProfileRow[]): Record<string, boolean> {
  return Object.fromEntries(rows.filter(isSelectable).map((row) => [row.name, true]))
}

/** The names to send: selectable rows still ticked, once each, in row order. */
export function pickedNames(rows: ProfileRow[], ticks: Record<string, boolean>) {
  const names = rows.filter((row) => isSelectable(row) && ticks[row.name] === true).map((row) => row.name)
  return [...new Set(names)]
}

export function stateKey(row: ProfileRow) {
  return `backupImport.aws.state.${STATES.includes(row.state) ? row.state : 'refused'}`
}

export function reasonKey(reason: string | undefined) {
  return `backupImport.aws.reason.${reason && REASONS.includes(reason) ? reason : 'other'}`
}

/** A write failure (apply) or a read failure (preview, `read_*`); an unknown one keeps its kind. */
export function errorKey(code: string) {
  const fallback = code.startsWith('read_') ? 'read_other' : 'other'
  return `backupImport.aws.errors.${ERRORS.includes(code) ? code : fallback}`
}
