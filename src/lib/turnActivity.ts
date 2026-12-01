// Folding a turn's work into one block: the tool calls (file edits with their
// diff cards too) and thinking collapse under a "N steps · M files edited"
// header (components/sessions/TurnActivityHeader.vue, placed by
// components/StreamLog.vue), while the prompt and every text the main agent
// wrote stay in view. Kept free of Vue / DOM /
// `@/` imports so it can be unit-tested with `node --test`.
import { editParts } from './editStats.ts'
import { toolFileTargets } from './toolFiles.ts'
import { engineTurns, hasThinkingText, isMainStep } from './turnModel.ts'
import { subagentGroups } from './subagentGroups.ts'

interface EntryLike {
  kind: string
  id?: string
  text?: string
  name?: string
  input?: unknown
  source?: string
  label?: string
  result?: { content?: string; is_error?: boolean }
  duration_ms?: number
  /** Written by a subagent (see lib/streamEvents `StreamEntry`). */
  sub?: boolean
  /** The Agent call a subagent's entry belongs to (see lib/streamEvents `StreamEntry`). */
  parent?: string
}

/** One turn's folded work. */
export interface TurnActivity {
  /** Entry index the header sits above: the block's first folded entry. */
  at: number
  /**
   * Entry whose identity keys the block's open / closed choice: the turn's
   * prompt (for a later engine turn of the same prompt, the `result` before
   * it), or `at` when that is before the loaded window. An entry, not an
   * index, so the choice survives older history being prepended.
   */
  keyAt: number
  /**
   * Folded entries, ascending. Entries between them that are not listed (the
   * main agent's text, a plan, a question to the user, an error) stay visible
   * even when folded, in their place.
   */
  members: number[]
  /**
   * The subagent entries listed inside the block's Agent cards (lib/subagentGroups),
   * ascending: not folded entries themselves, but what a ⌘F hit can open.
   */
  nested: number[]
  /** The main agent's tool calls and thinking blocks (a subagent's fold in, uncounted). */
  steps: number
  /** Distinct files the turn's successful edit / write calls touched. */
  filesEdited: number
  /** Tool calls that came back with an error. */
  errors: number
  /** The engine turn's wall time, from its result entry; null while running or unknown. */
  durationMs: number | null
  /** The turn is still being written. */
  running: boolean
}

export interface TurnActivityMap {
  blocks: TurnActivity[]
  /** Folded entry index → its block (index into `blocks`). */
  memberOf: Map<number, number>
  /** Entry index → the block whose header sits right above it. */
  headerAt: Map<number, number>
}

const lower = (s: string | undefined) => (s || '').toLowerCase()

// Tools the user has to read or answer: a question and a proposed plan stay in
// view when their turn is folded.
const SHOWN_TOOLS = new Set(['askuserquestion', 'exitplanmode'])
const EDIT_TOOLS = new Set(['edit', 'multiedit', 'write', 'notebookedit'])

/**
 * Whether an entry inside the work part of a turn folds away. Tool calls (file
 * edits too), thinking, diagnostic lines and skill / meta injections do. The
 * main agent's text never does: it is what the reader reads. Neither do a
 * prompt, the turn's result, stderr, a compaction divider, a slash command,
 * IDE context, a conductor nudge, a background task's wake-up, an interrupt
 * marker and the tools in SHOWN_TOOLS: they mark where the agent was woken or
 * stopped, or wait on the reader.
 */
export function foldsAway(e: EntryLike): boolean {
  switch (e.kind) {
    case 'tool':
      return !SHOWN_TOOLS.has(lower(e.name))
    case 'thinking':
    case 'log':
      return true
    case 'injected':
      return e.source !== 'session' && e.source !== 'task' && e.source !== 'interrupt'
    default:
      return false
  }
}

/**
 * The fold blocks of a log, one per engine turn (lib/turnModel), as rows of
 * buttons are placed in lib/turnActions `turnFooters`. An engine turn's work
 * part ends at the main agent's last step; its text, before or after that,
 * stays out of the block in its place, so a closed block reads as its header
 * and the text, an open one in the original order. A subagent's entries always
 * fold, wherever they are, and are not counted as steps; those shown inside
 * their Agent card (lib/subagentGroups) are no members at all, the card is. An
 * engine turn with neither a foldable step nor subagent work of its own gets
 * no block. While `running`, the open engine turn is the running one.
 */
export function turnActivity(entries: readonly EntryLike[], running: boolean): TurnActivityMap {
  const blocks: TurnActivity[] = []
  const memberOf = new Map<number, number>()
  const headerAt = new Map<number, number>()
  const subagents = subagentGroups(entries)

  for (const turn of engineTurns(entries, running)) {
    if (turn.lastStep === -1 && !turn.hasSub) continue
    const members: number[] = []
    const nested: number[] = []
    let steps = 0
    let errors = 0
    const files = new Set<string>()
    for (let i = turn.from; i <= turn.to; i++) {
      const e = entries[i]
      // Counted before the skips below: a subagent's edits, shown in its card, count too.
      if (e.kind === 'tool' && !e.result?.is_error && EDIT_TOOLS.has(lower(e.name))) {
        for (const f of toolFileTargets(e.input)) files.add(f)
      }
      // A settled thinking block with no text shows nowhere: nothing to fold.
      if (e.kind === 'thinking' && !hasThinkingText(e)) continue
      if (subagents.grouped.has(i)) continue
      if (e.sub) {
        members.push(i)
        continue
      }
      if (!foldsAway(e) || i > turn.lastStep) continue
      members.push(i)
      const children = subagents.childrenOf.get(i)
      if (children) nested.push(...children)
      if (!isMainStep(e)) continue
      steps++
      if (e.kind === 'tool' && e.result?.is_error) errors++
    }
    if ((!steps && !turn.hasSub) || !members.length) continue
    let durationMs: number | null = null
    if (turn.resultAt !== null) {
      const d = entries[turn.resultAt].duration_ms
      durationMs = typeof d === 'number' && d > 0 ? d : null
    }
    const b = blocks.length
    blocks.push({
      at: members[0],
      keyAt: turn.openAt >= 0 ? turn.openAt : members[0],
      members,
      nested,
      steps,
      filesEdited: files.size,
      errors,
      durationMs,
      running: turn.running,
    })
    headerAt.set(members[0], b)
    for (const i of members) memberOf.set(i, b)
  }
  return { blocks, memberOf, headerAt }
}

/**
 * Whether a block shows its entries. A choice the reader made on this block
 * wins; otherwise a ⌘F hit inside it or the viewer's "expand all" opens it.
 * A running turn's block is closed like any other: its steps stream in under
 * the header, whose count keeps up.
 */
export function activityOpen(opts: { choice?: boolean; findHit?: boolean; expandAll?: boolean }): boolean {
  if (typeof opts.choice === 'boolean') return opts.choice
  return !!opts.findHit || !!opts.expandAll
}

// The text a folded entry shows once its block is open: prose, the tool's name
// and the short string fields its header is built from (tool cards start
// collapsed), plus both sides of a file edit's diff, whose card starts open.
const HEADER_INPUT_KEYS = [
  'description', 'command', 'cmd', 'file_path', 'notebook_path', 'path', 'pattern', 'query', 'url',
  'subagent_type', 'message', 'toolName', 'serverName',
]

// The tools StreamLog shows as a diff card, open by default.
const DIFF_CARD_TOOLS = new Set(['edit', 'multiedit', 'write'])

function visibleText(e: EntryLike): string {
  if (e.kind === 'tool') {
    const parts = [e.name ?? '']
    const input = e.input
    if (typeof input === 'string') parts.push(input)
    else if (input && typeof input === 'object') {
      const o = input as Record<string, unknown>
      for (const k of HEADER_INPUT_KEYS) if (typeof o[k] === 'string') parts.push(o[k] as string)
      parts.push(...toolFileTargets(input))
      if (DIFF_CARD_TOOLS.has(lower(e.name))) {
        for (const d of editParts(e.name ?? '', input)) parts.push(d.before, d.after)
      }
    }
    return parts.join('\n')
  }
  if (e.kind === 'injected') return e.label ?? ''
  return e.text ?? ''
}

/**
 * Whether a ⌘F query appears in what a block shows when open, so the block can
 * open itself for the in-page highlight to land on. Errs on matching: opening
 * a block with nothing highlighted costs less than hiding a match.
 */
export function activityMatches(
  entries: readonly EntryLike[],
  block: Pick<TurnActivity, 'members'> & Partial<Pick<TurnActivity, 'nested'>>,
  query: string,
  caseSensitive = false,
): boolean {
  if (!query) return false
  const q = caseSensitive ? query : query.toLowerCase()
  const hit = (i: number) => {
    const e = entries[i]
    if (!e) return false
    const text = visibleText(e)
    return (caseSensitive ? text : text.toLowerCase()).includes(q)
  }
  return block.members.some(hit) || !!block.nested?.some(hit)
}

/**
 * The Agent cards whose subagent steps hold a ⌘F query → those steps, so the
 * card, its step list and the rows of those steps (lib/subagentGroups
 * `subagentStepDetail`) can open for the in-page highlight, like `activityMatches`.
 */
export function subagentFindHits(
  entries: readonly EntryLike[],
  childrenOf: ReadonlyMap<number, number[]>,
  query: string | undefined,
  caseSensitive = false,
): Map<number, number[]> {
  const hits = new Map<number, number[]>()
  if (!query) return hits
  for (const [card, children] of childrenOf) {
    const rows = children.filter((k) => activityMatches(entries, { members: [k] }, query, caseSensitive))
    if (rows.length) hits.set(card, rows)
  }
  return hits
}

/** Header duration: `850ms`, `12.3s`, `4m 05s`, `1h 02m`. */
export function formatActivityDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)}ms`
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)}s`
  const totalSec = Math.round(ms / 1000)
  const pad = (n: number) => String(n).padStart(2, '0')
  if (totalSec < 3600) return `${Math.floor(totalSec / 60)}m ${pad(totalSec % 60)}s`
  const totalMin = Math.floor(totalSec / 60)
  return `${Math.floor(totalMin / 60)}h ${pad(totalMin % 60)}m`
}
