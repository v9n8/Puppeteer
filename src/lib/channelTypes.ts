import { Hash, Send, Slack } from 'lucide-vue-next'
import { filterByFeature, type FeatureTree } from './featureGate.ts'

// Settings → Connections → Channels: where the Threads screen reads threads
// from. Each type keeps its own source of truth (Slack: an MCP server holding
// SLACK_MCP_XOXP_TOKEN) and its own editor; this registry only describes them,
// so the list, its filter, the "Add channel" picker and the row's Validate are
// built the same way for every type. Kept free of Vue / Tauri / `@/` imports
// for `node --test`.
//
// A type is listed only once it has real code: a service type a real validate
// command, an import type (a file the user picks, nothing to validate) its import
// commands, and every type at least one real consumer (the __tests__ check these
// against the code). ChannelsSettings.vue maps the type to its editor.

/** The chat source a thread comes from: the Threads screen's filter and badge. */
export type ThreadSource = 'slack' | 'discord' | 'telegram'

/** Where a channel's sources are used. */
export type ChannelConsumer = 'threads'

/** `service`: a live source with a token to validate; `import`: files the user picks. */
export type ChannelKind = 'service' | 'import'

export interface ChannelType {
  id: string
  labelKey: string
  /** The Add menu's entry when it is an action rather than the type's name. */
  addLabelKey?: string
  icon: typeof Slack
  /** Several types may feed one source (Telegram import and bot). */
  source: ThreadSource
  /** Hidden from the list, the picker and the filter while off (lib/featureGate). */
  feature: string
  /** Tauri command listing the type's sources; takes no argument. */
  listCommand: string
  kind: ChannelKind
  /** Tauri command checking one source; takes `{ id }`. Empty for an import type. */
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
    kind: 'service',
    listCommand: 'list_slack_channel_sources',
    validateCommand: 'validate_slack_channel_source',
    consumers: ['threads'],
  },
  {
    id: 'discord',
    labelKey: 'channels.types.discord',
    icon: Hash,
    source: 'discord',
    feature: 'integrations.discord',
    kind: 'service',
    listCommand: 'list_discord_bots',
    validateCommand: 'validate_discord_bot',
    consumers: ['threads'],
  },
  {
    id: 'telegramImport',
    labelKey: 'channels.types.telegramImport',
    addLabelKey: 'slackThread.telegram.import',
    icon: Send,
    source: 'telegram',
    feature: 'integrations.telegram',
    kind: 'import',
    listCommand: 'list_telegram_import_chats',
    validateCommand: '',
    consumers: ['threads'],
  },
  {
    id: 'telegramBot',
    labelKey: 'channels.types.telegramBot',
    icon: Send,
    source: 'telegram',
    feature: 'integrations.telegram',
    kind: 'service',
    listCommand: 'list_telegram_bots',
    validateCommand: 'validate_telegram_bot',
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

/** An imported chat as `list_telegram_import_chats` returns it. */
export interface ImportChatLike {
  key: string
  name: string
  threadCount: number
  lastImportAt: string | null
}

/** A bot as `list_telegram_bots` returns it (no token, ever). */
export interface BotSourceLike {
  id: string
  username: string
  hasToken: boolean
  /** The OS store could not be read: not "no token", and Validate stays available. */
  tokenUnreadable: boolean
  /** The store's name on this OS: the `{detail}` of store errors. */
  storeName: string
  stopped: boolean
  watched: number
  pending: number
  /** The pending-chat cap is reached: new groups are not listed until some are watched or ignored. */
  pendingFull: boolean
  lastUpdateAt: string | null
  lastError: string | null
}

/** The Discord bot as `list_discord_bots` returns it (no token, ever). */
export interface DiscordBotLike {
  id: string
  name: string
  hasToken: boolean
  tokenUnreadable: boolean
  storeName: string
  guildCount: number | null
  /** The bot is in 200 servers or more (one page is read). */
  guildsMore: boolean
  /** The bot's Message Content intent; `null` before the first check. */
  intentOn: boolean | null
  lastError: string | null
  checkedAt: string | null
}

export type AnySource = ChannelSourceLike | ImportChatLike | BotSourceLike | DiscordBotLike

/** Sources of each type, as their list commands return them. */
export type ChannelSources = Partial<Record<ChannelTypeId, readonly AnySource[]>>

function isImportChat(src: AnySource): src is ImportChatLike {
  return 'key' in src
}

function isBot(src: AnySource): src is BotSourceLike {
  return 'username' in src
}

function isDiscordBot(src: AnySource): src is DiscordBotLike {
  return 'guildCount' in src
}

/** The id of a source in its type's list (a row's `id`). */
export function sourceKey(src: AnySource): string {
  if (isImportChat(src)) return src.key
  return isBot(src) || isDiscordBot(src) ? src.id : src.serverId
}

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
  /** Import types: threads imported from the chat and when it was last imported. */
  threadCount?: number
  lastImportAt?: string | null
  /** Bot types: chats watched / waiting, the last message received, the last poll error code. */
  bot?: Pick<BotSourceLike, 'watched' | 'pending' | 'pendingFull' | 'lastUpdateAt' | 'lastError' | 'tokenUnreadable' | 'storeName'>
  /** The Discord bot: its servers, and its problem as a code (the intent being off is one). */
  discord?: Pick<DiscordBotLike, 'guildCount' | 'guildsMore' | 'lastError' | 'tokenUnreadable' | 'storeName'>
}

/** The error code of a bot whose Message Content intent is off (message text unreadable). */
export const CONTENT_INTENT_OFF = 'content_intent_off'

function status(s: ChannelSourceLike): ChannelStatus {
  if (!s.enabled) return 'off'
  return s.hasToken ? 'ready' : 'noToken'
}

/** One row per source of every given type, by type then list order. */
export function buildChannelRows(types: readonly ChannelType[], sources: ChannelSources): ChannelRow[] {
  return types.flatMap((def) => (sources[def.id as ChannelTypeId] ?? []).map((src): ChannelRow => {
    const type = def.id as ChannelTypeId
    if (isImportChat(src)) {
      return {
        type, id: src.key, label: src.name, team: null, projects: [], allProjects: false, status: 'ready',
        threadCount: src.threadCount, lastImportAt: src.lastImportAt,
      }
    }
    if (isBot(src)) {
      return {
        type, id: src.id, label: `@${src.username}`, team: null, projects: [], allProjects: false,
        status: src.hasToken || src.tokenUnreadable ? 'ready' : 'noToken',
        bot: {
          watched: src.watched, pending: src.pending, pendingFull: src.pendingFull, lastUpdateAt: src.lastUpdateAt,
          lastError: src.lastError, tokenUnreadable: src.tokenUnreadable, storeName: src.storeName,
        },
      }
    }
    if (isDiscordBot(src)) {
      return {
        type, id: src.id, label: src.name, team: null, projects: [], allProjects: false,
        status: src.hasToken || src.tokenUnreadable ? 'ready' : 'noToken',
        discord: {
          guildCount: src.guildCount, guildsMore: src.guildsMore, tokenUnreadable: src.tokenUnreadable, storeName: src.storeName,
          lastError: src.lastError ?? (src.intentOn === false ? CONTENT_INTENT_OFF : null),
        },
      }
    }
    return {
      type,
      id: src.serverId,
      label: src.serverName,
      team: src.team,
      projects: src.projects.map((p) => p.name),
      allProjects: src.allProjects,
      status: status(src),
    }
  }))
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
