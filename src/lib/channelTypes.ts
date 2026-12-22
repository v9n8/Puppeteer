import { Slack } from 'lucide-vue-next'
import { filterByFeature, type FeatureTree } from './featureGate.ts'

// Settings → Connections → Channels: where the Threads screen reads threads
// from. Each type keeps its own source of truth (Slack: an MCP server holding
// SLACK_MCP_XOXP_TOKEN) and its own editor; this registry only describes them,
// so the list, its filter, the "Add channel" picker and the row's Validate are
// built the same way for every type. Kept free of Vue / Tauri / `@/` imports
// for `node --test`.
//
// A type is listed only once it has a real validate command and at least one
// real consumer (the __tests__ check both against the code). ChannelsSettings.vue
// maps the type to its editor.

/** The chat source a thread comes from: the Threads screen's filter and badge. */
export type ThreadSource = 'slack' | 'discord' | 'telegram'

/** Where a channel's sources are used. */
export type ChannelConsumer = 'threads'

export interface ChannelType {
  id: string
  labelKey: string
  icon: typeof Slack
  /** Several types may feed one source (Telegram import and bot). */
  source: ThreadSource
  /** Hidden from the list, the picker and the filter while off (lib/featureGate). */
  feature: string
  /** Tauri command listing the type's sources; takes no argument. */
  listCommand: string
  /** Tauri command checking one source; takes `{ id }`. */
  validateCommand: string
  consumers: readonly ChannelConsumer[]
}

export const CHANNEL_TYPES = [
  {
    id: 'slack',
    labelKey: 'channels.types.slack',
    icon: Slack,
    source: 'slack',
    feature: 'integrations.slack',
    listCommand: 'list_slack_channel_sources',
    validateCommand: 'validate_slack_channel_source',
    consumers: ['threads'],
  },
] as const satisfies readonly ChannelType[]

export type ChannelTypeId = (typeof CHANNEL_TYPES)[number]['id']
export type ChannelFilter = ChannelTypeId | 'all'

export function isChannelTypeId(id: unknown): id is ChannelTypeId {
  return CHANNEL_TYPES.some((t) => t.id === id)
}

export function channelType(id: ChannelTypeId): ChannelType {
  return CHANNEL_TYPES.find((t) => t.id === id)!
}

/** Types whose feature is on, in registry order. */
export function enabledChannelTypes(tree: FeatureTree): ChannelType[] {
  return filterByFeature<ChannelType>([...CHANNEL_TYPES], tree)
}

/** A source as `list_slack_channel_sources` returns it (no token, ever). */
export interface ChannelSourceLike {
  serverId: string
  serverName: string
  enabled: boolean
  hasToken: boolean
  team: string | null
  projects: readonly { id: string; name: string }[]
  allProjects: boolean
}

/** Sources of each type, as their list commands return them. */
export type ChannelSources = Partial<Record<ChannelTypeId, readonly ChannelSourceLike[]>>

/**
 * - `off`: switched off app-wide, it lends nothing;
 * - `noToken`: no usable token is stored;
 * - `ready`: Validate may ask the service.
 */
export type ChannelStatus = 'off' | 'noToken' | 'ready'

export interface ChannelRow {
  type: ChannelTypeId
  id: string
  label: string
  team: string | null
  projects: string[]
  allProjects: boolean
  status: ChannelStatus
}

function status(s: ChannelSourceLike): ChannelStatus {
  if (!s.enabled) return 'off'
  return s.hasToken ? 'ready' : 'noToken'
}

/** One row per source of every given type, by type then list order. */
export function buildChannelRows(types: readonly ChannelType[], sources: ChannelSources): ChannelRow[] {
  return types.flatMap((def) => (sources[def.id as ChannelTypeId] ?? []).map((s) => ({
    type: def.id as ChannelTypeId,
    id: s.serverId,
    label: s.serverName,
    team: s.team,
    projects: s.projects.map((p) => p.name),
    allProjects: s.allProjects,
    status: status(s),
  })))
}

export function filterChannelRows(rows: readonly ChannelRow[], filter: ChannelFilter): ChannelRow[] {
  return filter === 'all' ? [...rows] : rows.filter((r) => r.type === filter)
}

/** A filter left pointing at a type that is off or unknown falls back to all. */
export function effectiveChannelFilter(filter: string, types: readonly ChannelType[]): ChannelFilter {
  return types.some((t) => t.id === filter) ? (filter as ChannelTypeId) : 'all'
}

/** The type filter is only worth showing with two types or more. */
export function showsTypeFilter(types: readonly ChannelType[]): boolean {
  return types.length > 1
}

export type ProjectsLine =
  | { key: 'channels.slack.allProjects' }
  | { key: 'channels.slack.noProject' }
  | { key: 'channels.slack.projects'; list: string }

/** The row's "which projects" line. */
export function projectsLine(row: Pick<ChannelRow, 'projects' | 'allProjects'>): ProjectsLine {
  if (row.allProjects) return { key: 'channels.slack.allProjects' }
  if (row.projects.length === 0) return { key: 'channels.slack.noProject' }
  return { key: 'channels.slack.projects', list: row.projects.join(', ') }
}

/**
 * What the list area shows: no type on, still loading, a failed list, the empty
 * hint (only once every list answered with nothing), or the rows.
 */
export type ChannelListState = 'noSource' | 'loading' | 'error' | 'empty' | 'rows'

export function channelListState(
  types: readonly ChannelType[],
  loaded: Partial<Record<string, boolean>>,
  failed: Partial<Record<string, unknown>>,
  rowCount: number,
): ChannelListState {
  if (types.length === 0) return 'noSource'
  if (rowCount > 0) return 'rows'
  if (types.some((t) => failed[t.id])) return 'error'
  if (types.some((t) => !loaded[t.id])) return 'loading'
  return 'empty'
}
