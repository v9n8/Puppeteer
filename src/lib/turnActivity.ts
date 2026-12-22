// Folding a turn's work into one block: the tool calls (file edits with their
// diff cards too), thinking and the main agent's short narration between them
// ("Reading the file…") collapse under a "N steps · M files edited" header
// (components/sessions/TurnActivityHeader.vue, placed by
// components/StreamLog.vue), so a closed block reads as its header and the
// answer. The prompt, the answer and any text long or structured enough to be
// a deliverable stay in view. Kept free of Vue / DOM / `@/` imports so it can
// be unit-tested with `node --test`.
import { editParts } from './editStats.ts'
import { toolFileTargets } from './toolFiles.ts'
import { engineTurns, hasThinkingText, isMainStep, type EngineTurn } from './turnModel.ts'
import { subagentGroups } from './subagentGroups.ts'

export interface EntryLike {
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
  /** Codex's word on a text: `commentary` or `final_answer` (see lib/streamEvents `StreamEntry`). */
  phase?: string
  /** A Codex async question the user answers (see lib/streamEvents `StreamEntry`). */
  question?: unknown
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
   * answer, a deliverable-like text, a plan, a question to the user, an error)
   * stay visible even when folded, in their place.
   */
  members: number[]
  /** The main agent's texts among `members` (its narration), ascending; shown faded when open. */
  narration: number[]
  /** While running: the first line of the latest folded narration; null when none or settled. */
  preview: string | null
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
 * main agent's text is not decided here: `turnActivity` folds it by where it
 * sits and how long it is (`foldsNarration`). Neither do a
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

// A text at least this long reads as a deliverable, whatever its shape.
const SIGNIFICANT_MIN_CHARS = 200
// Shorter than this, even a list or a heading is a narration ("- ok", "# next").
const STRUCTURED_MIN_CHARS = 40
// A heading or a list item at the start of a line.
const MARKDOWN_STRUCTURE = /^\s{0,3}(#{1,6}\s|[-*+]\s|\d+[.)]\s)/m

/**
 * Whether a text the agent wrote between tool calls is a deliverable (a
 * summary, findings, a plan) rather than a narration, so it stays in view
 * when its block is folded: 200+ characters, or 40+ with a heading / list, a
 * blank line between paragraphs or two lines with content.
 */
export function isSignificantText(raw: string): boolean {
  const text = raw.trim()
  if (!text) return false
  if (text.length >= SIGNIFICANT_MIN_CHARS) return true
  if (text.length < STRUCTURED_MIN_CHARS) return false
  if (MARKDOWN_STRUCTURE.test(text)) return true
  if (/\n\s*\n/.test(text)) return true
  return text.split('\n').filter((line) => line.trim()).length >= 2
}

/**
 * A running block header's one-line preview: the first line with content of
 * the latest narration that has some, whitespace collapsed; null when none.
 */
function narrationPreview(entries: readonly EntryLike[], narration: readonly number[]): string | null {
  for (let k = narration.length - 1; k >= 0; k--) {
    const line = (entries[narration[k]].text ?? '').split('\n').find((l) => l.trim())
    if (line) return line.replace(/\s+/g, ' ').trim()
  }
  return null
}

const isMainText = (e: EntryLike) => e.kind === 'text' && !e.sub

/**
 * Whether a main-agent text at `i` folds as narration. Codex's final answer,
 * a question to answer (like AskUserQuestion) and a deliverable-like text never do. In a settled turn only text before the
 * last step does, except the last one when nothing after the last step
 * answers (`keepOut`): a stopped turn still shows where it was. In a running
 * turn the text after the last step folds too: the next tool may follow it.
 */
function foldsNarration(e: EntryLike, i: number, turn: EngineTurn, keepOut: number): boolean {
  if (e.phase === 'final_answer' || e.question || isSignificantText(e.text ?? '')) return false
  if (turn.running) return true
  return i < turn.lastStep && i !== keepOut
}

/**
 * The text a settled turn with no answer keeps in view: its last main-agent
 * text with content, when no such text follows the last step; -1 otherwise.
 */
function lastNarrationKept(entries: readonly EntryLike[], turn: EngineTurn): number {
  if (turn.running) return -1
  let last = -1
  for (let i = turn.from; i <= turn.to; i++) {
    if (!isMainText(entries[i]) || !entries[i].text?.trim()) continue
    if (i > turn.lastStep) return -1
    last = i
  }
  return last
}

/**
 * The fold blocks of a log, one per engine turn (lib/turnModel), as rows of
 * buttons are placed in lib/turnActions `turnFooters`. An engine turn's work
 * part ends at the main agent's last step. Its text before that is narration
 * and folds in its place (see `foldsNarration`: not a deliverable-like one,
 * not the last one of a turn with no answer); the text after it is the answer
 * and stays out, except while the turn runs. So a closed block reads as its
 * header and the answer, an open one in the original order, the narration
 * counted as no step. A subagent's entries always
 * fold, wherever they are, and are not counted as steps; those shown inside
 * their Agent card (lib/subagentGroups) are no members at all, the card is. An
 * engine turn with neither a foldable step nor subagent work of its own gets
 * no block. While `running`, the open engine turn is the running one; as its
 * text decides the fold, a caller recomputes the map as that text streams.
 */
export function turnActivity(entries: readonly EntryLike[], running: boolean): TurnActivityMap {
  const blocks: TurnActivity[] = []
  const memberOf = new Map<number, number>()
  const headerAt = new Map<number, number>()
  const subagents = subagentGroups(entries)

  for (const turn of engineTurns(entries, running)) {
    if (turn.lastStep === -1 && !turn.hasSub) continue
    const members: number[] = []
    const narration: number[] = []
    const keepOut = lastNarrationKept(entries, turn)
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
      if (isMainText(e)) {
        if (foldsNarration(e, i, turn, keepOut)) {
          members.push(i)
          narration.push(i)
        }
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
      narration,
      preview: turn.running ? narrationPreview(entries, narration) : null,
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
 * (or the toolbar's "expand / fold all" made for it) wins; otherwise a ⌘F hit
 * inside it opens it. A running turn's block is closed like any other: its
 * steps stream in under the header, whose count keeps up.
 */
export function activityOpen(opts: { choice?: boolean; findHit?: boolean }): boolean {
  if (typeof opts.choice === 'boolean') return opts.choice
  return !!opts.findHit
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

export function visibleText(e: EntryLike): string {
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
