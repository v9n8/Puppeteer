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
  /** Every selectable entry compared with this machine; absent when that failed (`itemsError`) or in older responses. */
  items?: ItemPreview[]
  itemsError?: string
}

export type ItemState = 'new' | 'overwrite' | 'identical' | 'keepLocal'

/** One entry of the backup in the import dialog (`settings_backup/items.rs`). */
export interface ItemPreview {
  /** A `BACKUP_SECTION_KEYS` key. */
  section: string
  /** What `skipItems` names to leave the entry out. */
  key: string
  label: string
  state: ItemState
  /** The sealed part may hold a secret for it. */
  hasSecret: boolean
  /** A project path shaped for another OS. */
  foreignPath: boolean
  /** That path for the tooltip, invisible characters marked; absent when not foreign and in older responses. */
  foreignPathText?: string
  /** What an MCP server / worktree script launches, redacted and capped; absent for other sections and in older responses. */
  detail?: string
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
  /** Entries left out because they were unticked; absent in older responses. */
  skippedItems?: number
  /** The backup of the settings saved before the import; absent in older responses. */
  safetyBackup?: string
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
  'claudeAccounts', 'codexAccounts', 'notes', 'secretNotes', 'bookmarks', 'sessionFlags',
  'archivedSessions', 'slackThreads', 'channelBots', 'projects', 'responseStyles', 'worktreeScripts',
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

/** A section with more items than this starts collapsed in the import dialog, unless its entries run commands: those must be seen. */
export const COLLAPSE_OVER = 20

/** Sections whose entries run commands on this computer. */
const COMMAND_SECTIONS = new Set(['mcpServers', 'worktreeScripts'])

export type StateCounts = Record<ItemState, number>

export interface ItemGroup {
  section: string
  items: ItemPreview[]
  counts: StateCounts
}

/** Only a new or overwriting entry has something to write, so only it gets a checkbox. */
export function isSelectable(state: ItemState) {
  return state === 'new' || state === 'overwrite'
}

export function summaryCounts(items: ItemPreview[]): StateCounts {
  const counts: StateCounts = { new: 0, overwrite: 0, identical: 0, keepLocal: 0 }
  for (const item of items) counts[item.state]++
  return counts
}

/** Items by section, in the counts grid's order (unknown sections last), each with its state counts. */
export function groupItems(items: ItemPreview[]): ItemGroup[] {
  const order = new Map<string, number>(BACKUP_SECTION_KEYS.map((section, i) => [section, i]))
  const rank = (section: string) => order.get(section) ?? order.size
  const bySection = new Map<string, ItemPreview[]>()
  for (const item of items) {
    const list = bySection.get(item.section)
    if (list) list.push(item)
    else bySection.set(item.section, [item])
  }
  return [...bySection.entries()]
    .map(([section, list]) => ({ section, items: list, counts: summaryCounts(list) }))
    .sort((a, b) => rank(a.section) - rank(b.section))
}

export function startsCollapsed(group: ItemGroup) {
  return group.items.length > COLLAPSE_OVER && !COMMAND_SECTIONS.has(group.section)
}

/** Every selectable item ticked: the import writes everything unless the user unticks it. */
export function defaultTicks(items: ItemPreview[]): Record<string, boolean> {
  return Object.fromEntries(items.filter((item) => isSelectable(item.state)).map((item) => [item.key, true]))
}

/** The keys to send as `skipItems`: selectable items unticked, once each, in item order. */
export function skipList(items: ItemPreview[], ticks: Record<string, boolean>) {
  const keys = items.filter((item) => isSelectable(item.state) && ticks[item.key] === false).map((item) => item.key)
  return [...new Set(keys)]
}

/** True while a selectable MCP server or worktree script is still ticked (no tick entry counts as ticked, like the checkbox). */
export function runsCommands(items: ItemPreview[], ticks: Record<string, boolean>) {
  return items.some((item) => COMMAND_SECTIONS.has(item.section) && isSelectable(item.state) && ticks[item.key] !== false)
}

/** i18n key of an item's state badge: a worktree script kept local keeps this computer's commands, not a newer copy. */
export function itemStateKey(item: ItemPreview) {
  return item.section === 'worktreeScripts' && item.state === 'keepLocal'
    ? 'backupImport.items.keepLocalCommands'
    : `backupImport.items.${item.state}`
}
