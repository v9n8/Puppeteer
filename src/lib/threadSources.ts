import { CHANNEL_TYPES, enabledChannelTypes, type ThreadSource } from './channelTypes.ts'
import type { FeatureTree } from './featureGate.ts'

// The Threads screen's source filter and badge. Pure, for `node --test`.
// Threads carry their source since DV-91; older payloads without one are Slack.

export type SourceFilter = ThreadSource | 'all'

/** A thread's chat source; one without it predates the field and is Slack. */
export function threadSourceOf(th: { source?: string | null }): ThreadSource {
  const s = th.source
  return s === 'discord' || s === 'telegram' ? s : 'slack'
}

/** Sources with a registered type whose feature is on, in registry order. */
export function enabledThreadSources(tree: FeatureTree): ThreadSource[] {
  return [...new Set(enabledChannelTypes(tree).map((t) => t.source))]
}

/** A filter left pointing at a source that is off or unregistered falls back to all. */
export function effectiveSourceFilter(filter: SourceFilter, sources: readonly ThreadSource[]): SourceFilter {
  return filter !== 'all' && sources.includes(filter) ? filter : 'all'
}

export function filterThreadsBySource<T extends { source?: string | null }>(threads: readonly T[], filter: SourceFilter): T[] {
  return filter === 'all' ? [...threads] : threads.filter((th) => threadSourceOf(th) === filter)
}

/** The source filter is only worth showing with two sources or more. */
export function showsSourceFilter(sources: readonly ThreadSource[]): boolean {
  return sources.length > 1
}

/** The badge of a source: the icon of its first registered type. */
export function sourceIcon(source: ThreadSource): (typeof CHANNEL_TYPES)[number]['icon'] | null {
  return CHANNEL_TYPES.find((t) => t.source === source)?.icon ?? null
}

/** What the Threads screen's Add offers: a Slack or Discord link, a Telegram export or bot, by enabled source. */
export type AddAction = 'slackLink' | 'telegramImport' | 'telegramBot'

export function addActions(sources: readonly ThreadSource[]): AddAction[] {
  const out: AddAction[] = []
  if (sources.includes('slack') || sources.includes('discord')) out.push('slackLink')
  if (sources.includes('telegram')) out.push('telegramImport', 'telegramBot')
  return out
}

/** The thread header's "open the original" label, per source (a Discord thread opens in Discord). */
const OPEN_LINK_LABELS: Record<ThreadSource, string> = {
  slack: 'slackThread.header.openInSlack',
  discord: 'slackThread.header.openInDiscord',
  telegram: 'slackThread.header.openInTelegram',
}

export function openLinkLabelKey(source: ThreadSource): string {
  return OPEN_LINK_LABELS[source]
}

// Thread wording that names where a thread comes from ("Not fetched from Discord yet"):
// the `{source}` of those messages. Product names, never translated.
const SOURCE_NAMES: Record<ThreadSource, string> = { slack: 'Slack', discord: 'Discord', telegram: 'Telegram' }

export function sourceName(th: { source?: string | null }): string {
  return SOURCE_NAMES[threadSourceOf(th)]
}

/** An i18n key and its params. */
export interface SourceText {
  key: string
  params: Record<string, string>
}

/** The header's line before a thread's first fetch. */
export function notFetchedText(th: { source?: string | null }): SourceText {
  return { key: 'slackThread.header.notFetched', params: { source: sourceName(th) } }
}

/** The toast after Add: an existing thread is refreshed, a new one is fetched from its source. */
export function addedToastText(status: string, source: ThreadSource): SourceText {
  return status === 'existing'
    ? { key: 'slackThread.add.existing', params: {} }
    : { key: 'slackThread.add.added', params: { source: SOURCE_NAMES[source] } }
}

// Warnings whose text sends the user to Slack ("click a file to open it in Slack"): a thread
// of another source reads the neutral `<code>_other` text.
const SLACK_HINT_WARNINGS = new Set(['files_scope', 'files_partial'])

export function warningKey(code: string, th: { source?: string | null }): string {
  return SLACK_HINT_WARNINGS.has(code) && threadSourceOf(th) !== 'slack' ? `${code}_other` : code
}

/** The Add dialog's link field for the sources that are on: Slack-only keeps its texts. */
export interface AddLinkTexts {
  placeholderKey: string
  /** The info tip's lines: how to copy a link in each source that is on. */
  tipKeys: string[]
}

export function addLinkTexts(sources: readonly ThreadSource[]): AddLinkTexts {
  const slack = sources.includes('slack')
  const discord = sources.includes('discord')
  return {
    placeholderKey: slack && discord
      ? 'slackThread.add.urlPlaceholderAny'
      : discord ? 'slackThread.discord.urlPlaceholder' : 'slackThread.add.urlPlaceholder',
    tipKeys: [
      ...(slack || !discord ? ['slackThread.add.urlHint'] : []),
      ...(discord ? ['slackThread.discord.linkHint'] : []),
    ],
  }
}

/** The empty list's hint: how to add a thread from the sources that are on. */
export function emptyHintKey(sources: readonly ThreadSource[]): string {
  const slack = sources.includes('slack')
  if (slack && sources.includes('discord')) return 'slackThread.sidebar.emptyHintAny'
  if (!slack && sources.includes('discord')) return 'slackThread.sidebar.emptyHintDiscord'
  if (!slack && sources.includes('telegram')) return 'slackThread.sidebar.emptyHintTelegram'
  return 'slackThread.sidebar.emptyHint'
}
