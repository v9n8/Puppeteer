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

/** What the Threads screen's Add offers: a Slack link, a Telegram export or bot, by enabled source. */
export type AddAction = 'slackLink' | 'telegramImport' | 'telegramBot'

export function addActions(sources: readonly ThreadSource[]): AddAction[] {
  const out: AddAction[] = []
  if (sources.includes('slack')) out.push('slackLink')
  if (sources.includes('telegram')) out.push('telegramImport', 'telegramBot')
  return out
}
