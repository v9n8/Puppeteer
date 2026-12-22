// Wire types for Settings → Devices → Backup (file backup). Mirrors
// `src-tauri/src/commands/settings_backup.rs`.

import { formatDateTimeFull } from './dateFormat.ts'

export interface BackupInfo {
  exportedAt: string
  appVersion: string
  hasSecrets: boolean
  counts: Record<string, number>
  /** Full ids (`orchestration.schedules`) of opt-in features the backup would turn on here. */
  optInFeatures?: string[]
}

export interface ImportCounts {
  created: number
  updated: number
  unchanged: number
}

export interface ImportReport {
  counts: Record<string, ImportCounts>
  secretsImported: boolean
  warnings: string[]
  /** Opt-in features left off because they were not ticked. */
  skippedFeatures?: string[]
  /** The backup's accounts not signed in on this machine; absent in older responses. */
  needsSignIn?: AccountToSignIn[]
}

export type SignInKind = 'claude' | 'codex' | 'azure'

export interface AccountToSignIn {
  kind: SignInKind
  /** The local account's id: an account whose label existed here kept its own. */
  id: string
  label: string
}

/** i18n key of the account type name, shared with Settings → Accounts / Connections. */
export function signInKindKey(kind: SignInKind) {
  switch (kind) {
    case 'claude': return 'settings.accounts.typeClaude'
    case 'codex': return 'settings.accounts.typeCodex'
    case 'azure': return 'settings.connections.types.azure'
  }
}

export const BACKUP_SECTION_KEYS = [
  'settings', 'skills', 'rules', 'skillGroups', 'ruleGroups', 'agents', 'commands',
  'mcpServers', 'vpsServers',
  'githubAccounts', 'gitlabAccounts', 'awsAccounts', 'azureAccounts', 'googleAccounts',
  'claudeAccounts', 'codexAccounts', 'notes', 'secretNotes', 'bookmarks', 'sessionFlags', 'slackThreads', 'projects',
] as const

export function formatExportedAt(value: string) {
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? value : formatDateTimeFull(date)
}

/** i18n key of a feature's name, shared with Settings → Features. */
export function featureLabelKey(id: string) {
  return `features.prop.${id}`
}

/** i18n key of what turning the opt-in feature on lets Puppeteer do. */
export function featureRiskKey(id: string) {
  return `features.importConsent.risk.${id}`
}

/** The offered features the user ticked, in offered order: what `import_settings_backup` may turn on. */
export function tickedFeatureIds(offered: string[], checked: Record<string, boolean>) {
  return offered.filter((id) => checked[id])
}
