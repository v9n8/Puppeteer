// Zen mode of the run log: which entries hide, which hidden ones a ⌘F query
// brings back, and which entry keeps the reading position when the mode flips.
//
// Zen hides per entry (StreamLog's `zenHidden` prop → `v-show` on the entry
// wrapper); the entries array itself is never filtered, so the turn navigator's
// `[data-user-turn]` landmarks, the scroll memo and unread marks see the same
// list either way. The set below is also an entry's v-memo dep
// (lib/streamEntryMemo), so flipping Zen re-renders only the entries it changes.
// Kept free of Vue / DOM / `@/` imports so it can be unit-tested with `node --test`.
import { foldsAway, turnActivity, visibleText, type EntryLike } from './turnActivity.ts'
import { isTodoTool } from './todoWriteCard.ts'
import { isTaskCardTool } from './taskToolCard.ts'
import { isAgentToolName } from './subagentGroups.ts'

// Tools the reader has to see or answer: a question, a proposed plan, the
// agent's checklist and task cards, and sub-agent cards (they hold the work
// handed off, with its result).
const KEPT_TOOLS = new Set(['askuserquestion', 'exitplanmode'])

export function zenKeepsTool(name: string | undefined): boolean {
  const n = (name || '').toLowerCase()
  return KEPT_TOOLS.has(n) || isTodoTool(n) || isTaskCardTool(n) || isAgentToolName(n)
}

/**
 * Whether Zen hides an entry. `narration`: the entry is a main-agent text that
 * `turnActivity` would fold. A sub-agent's entries sit inside its Agent card,
 * which stays, so they are left alone. Failed tool calls hide too: the failure
 * still shows through the turn's `error` / `result` and the run status.
 */
export function zenHides(e: EntryLike, narration: boolean): boolean {
  if (e.sub) return false
  switch (e.kind) {
    case 'tool':
      return !zenKeepsTool(e.name)
    case 'thinking':
    case 'log':
    case 'system':
      return true
    case 'injected':
      return foldsAway(e)
    case 'text':
      return narration
    default:
      return false
  }
}

/** The indices Zen hides in a log. Same rule for Claude and Codex (its sidecar emits Claude-shaped entries). */
export function zenHiddenSet(entries: readonly EntryLike[], running: boolean): Set<number> {
  const narration = new Set<number>()
  for (const b of turnActivity(entries, running).blocks) for (const i of b.narration) narration.add(i)
  const hidden = new Set<number>()
  entries.forEach((e, i) => {
    if (zenHides(e, narration.has(i))) hidden.add(i)
  })
  return hidden
}

/**
 * Hidden entries that hold the ⌘F query, so Zen never causes a silent "no
 * match": what the card shows (name, header fields, file targets, diff) plus
 * the tool's result, which a collapsed card renders only once opened.
 */
export function zenFindReveal(
  entries: readonly EntryLike[],
  hidden: ReadonlySet<number>,
  query: string,
  caseSensitive = false,
): Set<number> {
  const reveal = new Set<number>()
  if (!query) return reveal
  const q = caseSensitive ? query : query.toLowerCase()
  for (const i of hidden) {
    const e = entries[i]
    if (!e) continue
    let text = visibleText(e)
    if (e.kind === 'tool' && e.result?.content) text += '\n' + e.result.content
    if ((caseSensitive ? text : text.toLowerCase()).includes(q)) reveal.add(i)
  }
  return reveal
}

/** What StreamLog hides: Zen's set minus the find reveals. */
export function zenVisible(hidden: ReadonlySet<number>, reveal: ReadonlySet<number>): Set<number> {
  if (!reveal.size) return new Set(hidden)
  const out = new Set<number>()
  for (const i of hidden) if (!reveal.has(i)) out.add(i)
  return out
}

/** An entry's box relative to the scroll container (px). */
export interface ZenAnchorItem {
  index: number
  top: number
  bottom: number
}

/**
 * The entry that keeps its place when Zen flips: the first one reaching into
 * the viewport that is shown after the flip too (`items` are shown now, in
 * order), with its offset from the viewport top. Null when none qualifies.
 */
export function pickZenAnchor(
  items: readonly ZenAnchorItem[],
  viewTop: number,
  hiddenAfter: ReadonlySet<number>,
): { index: number; delta: number } | null {
  for (const it of items) {
    if (it.bottom > viewTop && !hiddenAfter.has(it.index)) return { index: it.index, delta: it.top - viewTop }
  }
  return null
}

/**
 * Whether two index sets hold the same indices. The sets are rebuilt on every
 * streamed entry; the find bar searches again only when the reveal really
 * changes, so it does not jump back to its first match while the run streams.
 */
export function sameIndexSet(a: ReadonlySet<number>, b: ReadonlySet<number> | undefined): boolean {
  if (!b || a.size !== b.size) return false
  for (const i of a) if (!b.has(i)) return false
  return true
}
