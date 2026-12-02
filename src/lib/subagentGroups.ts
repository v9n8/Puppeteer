// A subagent's work shown inside the Agent card that started it, instead of in
// the main list: the entries it wrote carry `parent` (the Agent call's id, see
// lib/streamEvents `StreamEntry`), which ties them to that card. The card lists
// them as one-line steps (components/sessions/SubagentGroup.vue); lib/turnActivity
// leaves them out of the turn's fold block. Entries without `parent` (logs
// written before it existed) or whose Agent call is not loaded stay where they
// were. Kept free of Vue / DOM / `@/` imports so it can be unit-tested with
// `node --test`.
import { hasThinkingText } from './turnModel.ts'
import { toolFileTarget } from './toolFiles.ts'

interface EntryLike {
  kind: string
  id?: string
  name?: string
  text?: string
  label?: string
  input?: unknown
  result?: { content?: string }
  streaming?: boolean
  sub?: boolean
  parent?: string
}

export interface SubagentGroups {
  /** Agent call entry index → the entries its subagent wrote, ascending. */
  childrenOf: Map<number, number[]>
  /** Every entry listed in `childrenOf`: shown in its Agent card, not in the main list. */
  grouped: Set<number>
  /**
   * Grouped entry index → its card's index, for the first step of the latest
   * stretch of subagent work that arrives after a later prompt or turn result
   * (a background Agent): the card sits in an earlier, likely folded turn, so a
   * one-line pointer marks the spot. One per card: an earlier spot gives way to
   * a later one, so an agent busy over many turns leaves one line, not many.
   */
  lateAt: Map<number, number>
}

/** The flags of an entry a subagent wrote, from its event's `parent_tool_use_id`. */
export function subagentFlags(parentToolUseId: unknown): { sub: true; parent?: string } {
  return typeof parentToolUseId === 'string' && parentToolUseId
    ? { sub: true, parent: parentToolUseId }
    : { sub: true }
}

/** The tool that starts a subagent (`Task` on older CLIs). */
export function isAgentToolName(name: string | undefined): boolean {
  const n = (name || '').toLowerCase()
  return n === 'task' || n === 'agent'
}

/**
 * Group each subagent entry under the Agent card that shows it. A subagent's
 * own Agent call is a step inside its parent's card, so the work of that
 * nested subagent goes to the same card.
 */
export function subagentGroups(entries: readonly EntryLike[]): SubagentGroups {
  const childrenOf = new Map<number, number[]>()
  const grouped = new Set<number>()
  const lateAt = new Map<number, number>()
  // Card index → its current pointer's entry index.
  const lateOf = new Map<number, number>()
  // Agent call id → index of the card its subagent's entries show in.
  const cardOf = new Map<string, number>()
  // The latest prompt or turn result: subagent work after it is late for any card before it.
  let lastBoundary = -1
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i]
    if (!e.sub && (e.kind === 'user' || e.kind === 'result')) lastBoundary = i
    let card: number | undefined
    if (e.sub && e.parent) card = cardOf.get(e.parent)
    if (card !== undefined) {
      const list = childrenOf.get(card)
      if (lastBoundary > (list ? list[list.length - 1] : card)) {
        const prev = lateOf.get(card)
        if (prev !== undefined) lateAt.delete(prev)
        lateAt.set(i, card)
        lateOf.set(card, i)
      }
      if (list) list.push(i)
      else childrenOf.set(card, [i])
      grouped.add(i)
    }
    if (e.kind === 'tool' && e.id && isAgentToolName(e.name)) cardOf.set(e.id, card ?? i)
  }
  return { childrenOf, grouped, lateAt }
}

/** A child that shows a line in the card: a settled thinking block with no text shows nowhere. */
export function isShownStep(e: EntryLike): boolean {
  return e.kind !== 'thinking' || hasThinkingText(e)
}

/** The subagent's steps, counted like the main agent's: tool calls and thinking with text. */
export function subagentStepCount(entries: readonly EntryLike[], children: readonly number[]): number {
  let n = 0
  for (const k of children) {
    const e = entries[k]
    if (e && (e.kind === 'tool' || hasThinkingText(e))) n++
  }
  return n
}

/** Name of the subagent's latest tool call, for the card while it runs; '' when it has none yet. */
export function latestSubagentTool(entries: readonly EntryLike[], children: readonly number[] | undefined): string {
  if (!children) return ''
  for (let j = children.length - 1; j >= 0; j--) {
    const e = entries[children[j]]
    if (e?.kind === 'tool') return e.name ?? ''
  }
  return ''
}

// Input fields a step's line shows, first one present wins.
const LINE_INPUT_KEYS = ['description', 'command', 'cmd', 'pattern', 'query', 'url', 'path', 'message']

const firstLine = (s: string | undefined) => (s ?? '').trim().split('\n', 1)[0]

/** The one line a step shows after its name: what the call acts on, or the start of its text. */
export function subagentStepLine(e: EntryLike): string {
  if (e.kind === 'tool') {
    const file = toolFileTarget(e.input)
    if (file) return file
    const input = e.input
    if (typeof input === 'string') return firstLine(input)
    if (input && typeof input === 'object') {
      const o = input as Record<string, unknown>
      for (const k of LINE_INPUT_KEYS) if (typeof o[k] === 'string' && o[k]) return firstLine(o[k] as string)
    }
    return ''
  }
  if (e.kind === 'injected') return e.label || firstLine(e.text)
  return firstLine(e.text)
}

/**
 * What a step shows once its row is open: a tool's input fields (string values
 * as written, so a ⌘F query typed from them matches) and its output, or the
 * full text. With the row's name and line, it holds every field a ⌘F hit can
 * come from (lib/turnActivity `subagentFindHits`), so a row opened by a hit shows it.
 */
export function subagentStepDetail(e: EntryLike): string {
  if (e.kind !== 'tool') return e.text ?? ''
  const input = e.input
  let inputText = ''
  if (typeof input === 'string') inputText = input
  else if (input && typeof input === 'object') {
    inputText = Object.entries(input as Record<string, unknown>)
      .map(([k, v]) => `${k}: ${typeof v === 'string' ? v : JSON.stringify(v)}`)
      .join('\n')
  }
  return [inputText, e.result?.content ?? ''].filter(Boolean).join('\n\n')
}
