import {
  Cpu, Palette, Sparkles, Plug, Gauge,
  ToggleRight, Keyboard, Languages, Brain, Flag, Info, Boxes, Server, Route, HardDrive, ArchiveRestore,
} from 'lucide-vue-next'
import { MessageSquareText } from 'lucide-vue-next'
import { filterByFeature, type FeatureTree } from './featureGate.ts'
import { isConnectionTypeId, type ConnectionTypeId } from './connectionTypes.ts'

/** Headings of the Settings nav, in display order. */
export const SETTINGS_GROUPS = [
  { id: 'general', labelKey: 'settings.groups.general' },
  { id: 'ai', labelKey: 'settings.groups.ai' },
  { id: 'connections', labelKey: 'settings.groups.connections' },
  { id: 'system', labelKey: 'settings.groups.system' },
] as const

export type SettingsGroupId = (typeof SETTINGS_GROUPS)[number]['id']

/**
 * Sections of the Settings screen, in nav order within their `group`. Shared by
 * SettingsView and the command palette's Settings group, so a section added here
 * is reachable from both. `feature`: hidden while that module or prop
 * (lib/featureGate) is off. `beta`: the nav row shows the Beta badge. Route: `/settings/<id>`;
 * old `/settings?section=<id>` links redirect there (settingsRedirect).
 */
export const SETTINGS_SECTIONS = [
  { id: 'general', group: 'general', labelKey: 'settings.sections.general', icon: Palette },
  { id: 'flags', group: 'general', labelKey: 'settings.sections.flags', icon: Flag },
  { id: 'features', group: 'general', labelKey: 'settings.sections.features', icon: ToggleRight },
  // The ⌘K palette and the menu's shortcuts: two tabs (`?tab=palette|keymap`).
  { id: 'shortcuts', group: 'general', labelKey: 'settings.sections.shortcuts', icon: Keyboard, feature: 'app.command_palette' },
  { id: 'engines', group: 'ai', labelKey: 'settings.sections.engines', icon: Cpu },
  // Which models each engine may use (V3-63); every model picker filters by it.
  { id: 'model', group: 'ai', labelKey: 'settings.sections.model', icon: Boxes },
  { id: 'ai', group: 'ai', labelKey: 'settings.sections.ai', icon: Sparkles },
  { id: 'styles', group: 'ai', labelKey: 'settings.sections.styles', icon: MessageSquareText },
  { id: 'translate', group: 'ai', labelKey: 'settings.sections.translate', icon: Languages },
  { id: 'memory', group: 'ai', labelKey: 'settings.sections.memory', icon: Brain },
  // Context, quota and unattended thresholds; was "Sessions" (V3-60).
  { id: 'limits', group: 'ai', labelKey: 'settings.sections.limits', icon: Gauge },
  // Model / effort routing of delegated work (QO-06): switches, report, policy versions.
  { id: 'routing', group: 'ai', labelKey: 'settings.sections.routing', icon: Route },
  // GitHub, GitLab, AWS, Azure and Google accounts (lib/connectionTypes); each type
  // is gated inside the screen, and `?section=github` etc. open it filtered.
  { id: 'connections', group: 'connections', labelKey: 'settings.sections.connections', icon: Plug },
  // MCP servers, defined once for the app (V3-51); per Project they are switched in Project > Connections.
  { id: 'mcp', group: 'connections', labelKey: 'settings.sections.mcp', icon: Server },
  // Was the Backup tab of Devices; old `?tab=backup` / `?section=sync` links land here.
  { id: 'backup', group: 'system', labelKey: 'settings.sections.backup', icon: ArchiveRestore },
  // Auto-clean age of old files (storage_cleanup); the overview is on the Stats page.
  { id: 'storage', group: 'system', labelKey: 'settings.sections.storage', icon: HardDrive },
  { id: 'about', group: 'system', labelKey: 'settings.sections.about', icon: Info },
] as const

export type SettingsSectionId = (typeof SETTINGS_SECTIONS)[number]['id']

/** A section's Beta mark (the shared tip), or none. */
export function sectionBeta(id: SettingsSectionId): true | undefined {
  // Typed wide: while no section has `beta`, `'beta' in s` would narrow it to never.
  const s: { id: SettingsSectionId; beta?: true } = SETTINGS_SECTIONS.find((x) => x.id === id)!
  return s.beta
}

/** i18n key of a group's heading. */
export function groupLabelKey(group: SettingsGroupId): string {
  return SETTINGS_GROUPS.find((g) => g.id === group)!.labelKey
}

/** i18n keys of the "Settings › group › section" trail in the header / window title. */
export function settingsCrumbKeys(id: SettingsSectionId): [string, string, string] {
  const s = SETTINGS_SECTIONS.find((x) => x.id === id)!
  return ['settings.title', groupLabelKey(s.group), s.labelKey]
}

/**
 * The Settings nav: each group with its sections whose feature is on, in group
 * order. A group whose sections are all switched off is left out, so no heading
 * is drawn over nothing.
 */
export function settingsNav<S extends { group: SettingsGroupId; feature?: string }>(
  sections: readonly S[],
  tree: FeatureTree,
): { id: SettingsGroupId; labelKey: string; sections: S[] }[] {
  const visible = filterByFeature([...sections], tree)
  return SETTINGS_GROUPS
    .map((g) => ({ id: g.id, labelKey: g.labelKey, sections: visible.filter((s) => s.group === g.id) }))
    .filter((g) => g.sections.length > 0)
}

/** Where a Settings link lands: the section, plus the tab or filter it implies. */
export interface SettingsPlace {
  section: SettingsSectionId
  shortcutsTab?: 'palette' | 'keymap'
  connectionsFilter?: ConnectionTypeId
  /** MCP: the server to select (`?id=`), or the add form (`?new=1`). */
  mcpServerId?: string
  mcpNew?: boolean
  /** About: the release (`?release=`) to open and scroll to. */
  release?: string
  /** Features: switch ids (`integrations`, `integrations.google`) whose groups open and rows light up (`?feature=a,b`). */
  features?: string[]
  /** Any section: the row (its search-id) to scroll to, light and focus once shown (`?row=`). */
  row?: string
}

/** Settings › Features opened on `ids`: the target of every "Turn on in Features" link. */
export function featuresPlace(ids: string[]): SettingsPlace {
  return ids.length ? { section: 'features', features: [...ids] } : { section: 'features' }
}

// The command palette and Keyboard shortcuts were sections of their own: now tabs of `shortcuts`.
const SHORTCUTS_TAB_OF: Record<string, 'palette' | 'keymap'> = { palette: 'palette', keymap: 'keymap' }
// Claude Accounts and Engine Paths were sections of their own: now the engine cards of `engines`.
// Usage & Budget, then AI › Sessions, are now AI › Limits. Notes' only option moved into the
// Notes screen: its old links open Features, where the note switches are. Backup (once Sync, then
// a tab of Devices) has its own section again. Remote control (Devices, once `remote`) left Settings
// for its own screen: the router sends those links there first (isLegacyRemoteLink), so only
// their Backup links still reach Settings.
const MERGED_INTO: Record<string, SettingsSectionId> = {
  claude: 'engines', engine: 'engines', usage: 'limits', sessions: 'limits', notes: 'features',
  sync: 'backup', devices: 'backup', remote: 'backup',
}

/** Remote control's own screen (lib/navigation). */
export const REMOTE_PATH = '/remote'

/**
 * Whether a Settings link (`section` from `?section=` or the path) meant Remote control, which
 * left Settings for its own screen. The Backup links of those ids (its old tab, its card's row)
 * still mean Settings › Backup.
 */
export function isLegacyRemoteLink(section: unknown, query: Record<string, unknown>): boolean {
  return (section === 'remote' || section === 'devices') && query.tab !== 'backup' && query.row !== 'devices-backup'
}

/**
 * Resolves a deep link's section id, old ids included. GitHub, GitLab, AWS, Azure
 * and Google were sections too: now Connections, filtered to that type. An unknown
 * id gives `null` (the caller keeps whatever is open).
 */
export function resolveSettingsPlace(target: unknown): SettingsPlace | null {
  if (typeof target !== 'string') return null
  const id = MERGED_INTO[target] ?? target
  if (SHORTCUTS_TAB_OF[id]) return { section: 'shortcuts', shortcutsTab: SHORTCUTS_TAB_OF[id] }
  if (isConnectionTypeId(id)) return { section: 'connections', connectionsFilter: id }
  return isSettingsSectionId(id) ? { section: id } : null
}

/** True for a section id of the nav (not an old id that only redirects). */
export function isSettingsSectionId(id: unknown): id is SettingsSectionId {
  return typeof id === 'string' && SETTINGS_SECTIONS.some((s) => s.id === id)
}

/** A Settings route: `/settings/<section>` plus its query (`?tab=` of Shortcuts, `?type=` of Connections, …). */
export interface SettingsLocation {
  path: string
  query: Record<string, string>
}

/** The route of a place; `extra` carries the caller's other query keys (`?new=1`…). */
export function settingsLocation(place: SettingsPlace, extra: Record<string, string> = {}): SettingsLocation {
  const query = { ...extra }
  if (place.shortcutsTab) query.tab = place.shortcutsTab
  if (place.connectionsFilter) query.type = place.connectionsFilter
  if (place.mcpServerId) query.id = place.mcpServerId
  else if (place.mcpNew) query.new = '1'
  if (place.release) query.release = place.release
  if (place.features?.length) query.feature = place.features.join(',')
  if (place.row) query.row = place.row
  return { path: `/settings/${place.section}`, query }
}

/** The same route as one string, for a window without this app's router (SCREEN_OPEN_ROUTE). */
export function settingsHref(loc: SettingsLocation): string {
  const qs = new URLSearchParams(loc.query).toString()
  return qs ? `${loc.path}?${qs}` : loc.path
}

/**
 * Where an old MCP screen link goes (`/mcp`, `/mcp/new`, `/mcp/<id>/edit`): Settings › MCP,
 * keeping the selection the link named (`?id=`, `?new=1`).
 */
export function mcpLegacyLocation(query: Record<string, unknown>, id?: string): SettingsLocation {
  const extra: Record<string, string> = {}
  if (id) extra.id = id
  else if (typeof query.id === 'string' && query.id) extra.id = query.id
  else if (query.new === '1') extra.new = '1'
  return settingsLocation({ section: 'mcp' }, extra)
}

/**
 * Where an old `/settings?section=<id>` link goes: the section's route, old ids
 * through resolveSettingsPlace (`github` → Connections `?type=github`, `sync` →
 * Backup…). No or an unknown id → General. The link's other query
 * keys are kept, so the caller's intent (`?new=1`) survives.
 */
export function settingsRedirect(query: Record<string, unknown>): SettingsLocation {
  const { section, ...rest } = query
  const extra: Record<string, string> = {}
  for (const [k, v] of Object.entries(rest)) if (typeof v === 'string') extra[k] = v
  return settingsLocation(resolveSettingsPlace(section) ?? { section: 'general' }, extra)
}

// A `?feature=` id is one registry id (`[\w.]`, like featureErrorMessage reads them): the
// value crosses windows and ends up in a `[data-settings-id="…"]` selector.
const FEATURE_ID = /^[\w.]+$/
// Far above any hint (a few ids); bounds what a pasted link can make the screen look for.
const MAX_FEATURE_IDS = 20

/** The switch ids of a `?feature=a,b` value: well-formed, once each, at most MAX_FEATURE_IDS. */
function featureIdsFromQuery(value: unknown): string[] {
  if (typeof value !== 'string') return []
  const ids = value.split(',').map((id) => id.trim()).filter((id) => FEATURE_ID.test(id))
  return [...new Set(ids)].slice(0, MAX_FEATURE_IDS)
}

// A `?row=` value is one SettingsRow search-id (`ai-verifyOnStop`): it crosses windows and
// ends up in a `[data-settings-id="…"]` selector, so quotes, brackets and spaces never pass.
const ROW_ID = /^[\w.-]{1,64}$/

/**
 * The place `/settings/:section` shows. An old id in the path resolves like a
 * deep link; an unknown one shows General. `?tab=` / `?type=` pick the Shortcuts
 * tab or the Connections filter; `?id=` / `?new=1` the MCP selection;
 * `?feature=` the Features switches to open and light; `?row=` the row to light in any section.
 */
export function settingsPlaceFromRoute(params: Record<string, unknown>, query: Record<string, unknown>): SettingsPlace {
  const place: SettingsPlace = { ...(resolveSettingsPlace(params.section) ?? { section: 'general' }) }
  if (place.section === 'shortcuts' && (query.tab === 'palette' || query.tab === 'keymap')) place.shortcutsTab = query.tab
  if (place.section === 'connections' && isConnectionTypeId(query.type)) place.connectionsFilter = query.type
  if (place.section === 'mcp' && typeof query.id === 'string' && query.id) place.mcpServerId = query.id
  else if (place.section === 'mcp' && query.new === '1') place.mcpNew = true
  if (place.section === 'about' && typeof query.release === 'string' && query.release) place.release = query.release
  if (place.section === 'features') {
    const features = featureIdsFromQuery(query.feature)
    if (features.length) place.features = features
  }
  if (typeof query.row === 'string' && ROW_ID.test(query.row)) place.row = query.row
  return place
}
