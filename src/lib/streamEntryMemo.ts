// The v-memo of one entry of components/StreamLog.vue, and the two folds it
// shares with the template. Kept free of Vue / Tauri / `@/` imports so it can
// be unit-tested with `node --test`.
import type { StreamEntry } from './streamEvents.ts'
import type { TurnActivityMap } from './turnActivity.ts'
import type { SubagentGroups } from './subagentGroups.ts'
import type { QuoteSetView } from './quote.ts'
import { footerMemoKey, type TurnFooter } from './turnActions.ts'
import type { FailureRows } from './turnFailureRows.ts'
import { isTaskCardTool } from './taskToolCard.ts'
import { isEditTool, isPlanTool } from './streamLogTools.ts'

/** What StreamLog's entries read: its props and state, as one value per render. */
export interface EntryMemoView {
  entries: readonly StreamEntry[]
  running: boolean
  locale: string
  activity: TurnActivityMap
  blockOpen: readonly boolean[]
  subagents: SubagentGroups
  subagentFind: ReadonlyMap<number, number[]>
  thinkingHits: ReadonlySet<number>
  footers: ReadonlyMap<number, TurnFooter>
  /** A cut turn's failed result and its mark, which read each other (lib/turnFailureRows). */
  failureRows: FailureRows
  expanded: Readonly<Record<number, boolean>>
  copiedCmd: Readonly<Record<number, boolean>>
  expandedCompacts: ReadonlySet<number>
  expandedMessages: ReadonlySet<number>
  /** The text entry being streamed; its typewriter re-renders itself (StreamingText.vue). */
  streamingTextIndex: number
  stepsSeq: number | undefined
  thinkingOpened: (e: StreamEntry) => boolean
  quoteSets: ReadonlyMap<string, QuoteSetView> | undefined
  fileListVersion: number | undefined
  promptPathsVersion: number
  renderText: unknown
  /**
   * The renderer's output for a fixed text. lib/markdown's renderText keeps its
   * identity but returns escaped text until markdown-it loads: this changes then.
   */
  renderSample: string
  fileMatcher: unknown
  pathChecker: unknown
  runId: string | null | undefined
  canOpenSubagent: boolean
  /** Entries Zen mode hides (lib/zenEntries); StreamLog `v-show`s them out. */
  zenHidden: ReadonlySet<number> | undefined
}

/**
 * A sub-agent's entry (shown in its Agent card), a step of a closed block, or a
 * session banner repeating the one before it (`repeat`): not rendered in the list.
 */
export function entryFolded(v: EntryMemoView, i: number): boolean {
  if (v.subagents.grouped.has(i)) return true
  const entry = v.entries[i]
  if (entry?.kind === 'system' && entry.repeat) return true
  const bi = v.activity.memberOf.get(i)
  return bi !== undefined && !v.blockOpen[bi]
}

/** How a shown entry sits in its block: on the rail, or on its last stretch (no rail tail below it). '' = not in a block. */
export function entryStepClass(v: EntryMemoView, i: number): '' | 'turn-step' | 'turn-step turn-step-last' {
  const bi = v.activity.memberOf.get(i)
  if (bi === undefined) return ''
  const m = v.activity.blocks[bi].members
  return m[m.length - 1] === i ? 'turn-step turn-step-last' : 'turn-step'
}

/** The header above entry `i`: its block, open state and what it shows (TurnActivityHeader). '' = none. */
function headerKey(v: EntryMemoView, i: number): string {
  const bi = v.activity.headerAt.get(i)
  if (bi === undefined) return ''
  const b = v.activity.blocks[bi]
  return [bi, v.blockOpen[bi], b.steps, b.filesEdited, b.errors, b.running, b.preview ?? '', b.durationMs ?? ''].join('|')
}

/**
 * The v-memo deps of entry `i`: every value its markup reads (late mark,
 * block header, body, row of buttons), so a hit is never stale. The entry is
 * cached as a whole, children's props included: a value added to that markup
 * must be added here. Same length for every entry.
 */
export function entryMemo(v: EntryMemoView, entry: StreamEntry, i: number): unknown[] {
  const last = i === v.entries.length - 1
  const f = v.footers.get(i)
  const bi = v.activity.memberOf.get(i)
  const card = v.subagents.lateAt.get(i)
  const thinking = entry.kind === 'thinking'
  // Entries that hand the whole list to a child or scan it: a new array (history paging) re-renders them.
  const question = entry.kind === 'text' && !!entry.question
  const readsOthers = question || card !== undefined || v.subagents.childrenOf.has(i) || (entry.kind === 'tool' && isTaskCardTool(entry.name))
  return [
    entry,
    // A tool result attaches to the same object, in place.
    entry.kind === 'tool' ? entry.result : undefined,
    v.expanded[i],
    v.expandedCompacts.has(i),
    v.copiedCmd[i],
    v.expandedMessages.has(i),
    v.running && last,
    i === v.streamingTextIndex,
    f ? `${footerMemoKey(f)}:${f.promptAt}` : '',
    entryStepClass(v, i),
    entry.kind === 'user' && entry.quoteSet ? v.quoteSets?.get(entry.quoteSet) ?? null : null,
    v.fileListVersion,
    entry.kind === 'user' ? v.promptPathsVersion : 0,
    v.subagents.childrenOf.get(i)?.length,
    v.subagentFind.get(i)?.join(),
    v.thinkingHits.has(i),
    thinking && v.thinkingOpened(entry),
    thinking ? v.stepsSeq : undefined,
    v.locale,
    entryFolded(v, i),
    bi !== undefined && v.activity.blocks[bi].narration.includes(i),
    headerKey(v, i),
    card === undefined ? '' : `${card}|${v.subagents.childrenOf.get(card)?.length ?? 0}`,
    // The card the late mark describes is replaced on task progress.
    card === undefined ? undefined : v.entries[card],
    v.running && !last,
    v.renderText,
    v.renderSample,
    v.fileMatcher,
    v.pathChecker,
    v.runId,
    v.canOpenSubagent,
    v.zenHidden?.has(i) ?? false,
    readsOthers ? v.entries : null,
    // A question's card reads the user messages after it, pushed in place.
    question ? v.entries.length : 0,
    v.failureRows.key(i),
  ]
}

/**
 * Whether `list` still holds the entries of `seen` at the same indices: the
 * same array (changed in place), or a new one that only appends (the
 * side chat rebuilds its array on every streamed entry; "show later history"
 * appends a page). Checks the two ends only, so it stays O(1) per update.
 * StreamLog clears its other index-keyed state (open dividers, "copied"
 * flashes) when this is false, the same moment `openToolCards` resets.
 */
export function extendsSeen(seen: readonly unknown[] | null, seenLength: number, list: readonly unknown[]): boolean {
  if (seen === list) return true
  return !!seen && seenLength > 0 && list.length >= seenLength && list[0] === seen[0] && list[seenLength - 1] === seen[seenLength - 1]
}

/**
 * Where StreamLog's tool-open watcher resumes: past the `seenLength` entries of
 * `seen`, less `back` (a fold can splice an entry out of the tail, shifting an
 * unseen one below); 0 for a list that does not extend `seen` (a prepended
 * page, a jump, another run, a shorter list).
 */
export function scanStart(seen: readonly unknown[] | null, seenLength: number, list: readonly unknown[], back = 50): number {
  if (list.length < seenLength || !extendsSeen(seen, seenLength, list)) return 0
  return Math.max(0, seenLength - back)
}

/**
 * StreamLog's tool-open watcher: each tool card from `scanStart` on gets its
 * default open state unless the user set one. Plans are meant to be read and
 * edits show their diff, so both start open; other tools only when they
 * errored. A list that does not extend `seen` (a prepended page, a jump, or
 * another array of the same length) starts from an empty map: the old indices
 * name other entries. Returns the map to keep.
 */
export function openToolCards(seen: readonly StreamEntry[] | null, seenLength: number, list: readonly StreamEntry[], expanded: Record<number, boolean>): Record<number, boolean> {
  const open = extendsSeen(seen, seenLength, list) ? expanded : {}
  for (let i = scanStart(seen, seenLength, list); i < list.length; i++) {
    const e = list[i]
    if (e.kind === 'tool' && open[i] === undefined) open[i] = isPlanTool(e.name) || isEditTool(e.name) || !!e.result?.is_error
  }
  return open
}
