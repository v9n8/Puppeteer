// Skills and MCP servers the composer's `@` popup offers next to project files.
// The engine lists them on `system/init`; mentioning one only puts its name in
// the message as text, the agent decides whether to use it.
import type { StreamEntry } from './streamEvents'

export interface MentionSource {
  kind: 'skill' | 'mcp'
  name: string
}

export const MENTION_SOURCE_LIMIT = 8

// An `@` token ends at whitespace (the popup's query and the chips alike), so a
// name with a space (claude.ai connectors: `claude.ai Slack`) could be neither
// narrowed nor chipped; such names are left out.
const hasSpace = (name: string) => /\s/.test(name)

/**
 * Skills, then MCP servers, from the newest `system` entry. Null when there is
 * no init yet or the newest one lists neither (Codex): an older init may belong
 * to another engine, so it is not reached back to.
 */
export function mentionSources(entries: readonly StreamEntry[]): MentionSource[] | null {
  for (let i = entries.length - 1; i >= 0; i--) {
    const e = entries[i]
    if (e.kind !== 'system') continue
    if (!e.skills && !e.mcpServers) return null
    return [
      ...(e.skills ?? []).filter((n) => !hasSpace(n)).map((name): MentionSource => ({ kind: 'skill', name })),
      ...(e.mcpServers ?? []).filter((n) => !hasSpace(n)).map((name): MentionSource => ({ kind: 'mcp', name })),
    ]
  }
  return null
}

/**
 * The composer's sources: the live session's entries decide once they hold an
 * init; the log on screen only fills in before that. So a live Codex init gives
 * none even over a Claude log, the same "newest init decides" rule across both.
 */
export function composerMentionSources(
  live: readonly StreamEntry[],
  history: readonly StreamEntry[],
): MentionSource[] {
  const entries = live.some((e) => e.kind === 'system') ? live : history
  return mentionSources(entries) ?? []
}

// Higher = more relevant, 0 = no match. Plugin skills are `plugin:skill`, so the
// part after the last `:` counts as a prefix too (`@docx` finds `anthropic-skills:docx`).
function scoreSource(name: string, q: string): number {
  const n = name.toLowerCase()
  if (n.startsWith(q)) return 3
  if (n.slice(n.lastIndexOf(':') + 1).startsWith(q)) return 2
  return n.includes(q) ? 1 : 0
}

/** Case-insensitive match, best first; ties keep the input order. At most MENTION_SOURCE_LIMIT. */
export function matchMentionSources(sources: readonly MentionSource[], query: string): MentionSource[] {
  const q = query.toLowerCase()
  if (!q) return sources.slice(0, MENTION_SOURCE_LIMIT)
  return sources
    .map((s) => ({ s, score: scoreSource(s.name, q) }))
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score)
    .slice(0, MENTION_SOURCE_LIMIT)
    .map((x) => x.s)
}

/** Resolver for the composer's chips: an exact (case-sensitive) name, else null. */
export function sourceMatcher(sources: readonly MentionSource[]): (raw: string) => string | null {
  const names = new Set(sources.map((s) => s.name))
  return (raw) => (names.has(raw) ? raw : null)
}
