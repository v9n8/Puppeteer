// Wire types for Settings → Devices → Backup (file backup). Mirrors
// `src-tauri/src/commands/settings_backup.rs`.

import { formatDateTimeFull } from './dateFormat.ts'

export interface BackupInfo {
  exportedAt: string
  appVersion: string
  hasSecrets: boolean
  counts: Record<string, number>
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
}

export const BACKUP_SECTION_KEYS = [
  'settings', 'skills', 'rules', 'skillGroups', 'ruleGroups', 'agents', 'commands',
  'mcpServers', 'vpsServers',
  'githubAccounts', 'gitlabAccounts', 'awsAccounts', 'azureAccounts', 'googleAccounts',
  'claudeAccounts', 'codexAccounts', 'notes', 'secretNotes', 'todos', 'bookmarks', 'sessionFlags', 'slackThreads', 'projects',
] as const

export function formatExportedAt(value: string) {
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? value : formatDateTimeFull(date)
}
