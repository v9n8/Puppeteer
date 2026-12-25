// A sent prompt's reference blocks read back for its bubble (SE-48): the
// attached files block at its end (lib/outgoingPrompt) and the referenced
// sessions / side chats blocks before it (lib/sessionMentions) become groups
// the bubble draws as chips, so the reader sees what was attached, not the
// words the agent needs. Read only from the end, and only when every line of a
// block is one the builders write: anything else stays text. The prompt itself
// is never changed. Relative imports only: node --test loads this file as is.
import { SESSION_REF_HEAD, SIDE_CHAT_REF_HEAD, SIDE_CHAT_REF_HOWTO, SIDE_CHAT_REF_TAIL } from './sessionMentions.ts'
import { bubbleBlocks, type BubbleBlock } from './userBubbleBlocks.ts'

export interface SentRunRef {
  runId: string
  title: string
  sideChat: boolean
}

export type SentRefGroup =
  | { kind: 'files'; paths: string[] }
  | { kind: 'sessions' | 'sideChats'; refs: SentRunRef[] }

export type SentPromptBlock = BubbleBlock & { refs?: SentRefGroup }

const FILE_LINE = /^- `([^`\n]+)`$/
const SESSION_LINE = /^- «(.*)» \(run id ([0-9A-Za-z-]+)\)$/
const SIDE_LINE_END = `). ${SIDE_CHAT_REF_HOWTO}`
const SIDE_LINE = new RegExp(`^- «(.*)»${escapeRe(SIDE_CHAT_REF_TAIL)} \\(run id ([0-9A-Za-z-]+)$`)

function escapeRe(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

/** Each line matched by `read`, or null when any line is not one. */
function readLines<T>(lines: readonly string[], read: (line: string) => T | null): T[] | null {
  if (!lines.length) return null
  const out: T[] = []
  for (const line of lines) {
    const v = read(line)
    if (v === null) return null
    out.push(v)
  }
  return out
}

function readSideLine(line: string): SentRunRef | null {
  if (!line.endsWith(SIDE_LINE_END)) return null
  const m = SIDE_LINE.exec(line.slice(0, -SIDE_LINE_END.length))
  return m ? { runId: m[2], title: m[1], sideChat: true } : null
}

function readSessionLine(line: string): SentRunRef | null {
  const m = SESSION_LINE.exec(line)
  return m ? { runId: m[2], title: m[1], sideChat: false } : null
}

/** A sessions or side chats block (one paragraph), or null. */
function runGroup(paragraph: string): SentRefGroup | null {
  const [head, ...lines] = paragraph.split('\n')
  if (head === SIDE_CHAT_REF_HEAD) {
    const refs = readLines(lines, readSideLine)
    return refs && { kind: 'sideChats', refs }
  }
  if (head === SESSION_REF_HEAD) {
    const refs = readLines(lines, readSessionLine)
    return refs && { kind: 'sessions', refs }
  }
  return null
}

/** The files block ending `text` under one of `fileLabels` (the prompt's own text before it), or null. */
function splitFiles(text: string, fileLabels: readonly string[]): { text: string; group: SentRefGroup } | null {
  for (const label of fileLabels) {
    // The last label first: the typed text may start with the label words too.
    const last = text.lastIndexOf(`\n\n${label}\n`)
    const at = last >= 0 ? last : text.startsWith(`${label}\n`) ? 0 : -1
    if (at < 0) continue
    const start = last >= 0 ? at + 2 : 0
    const paths = readLines(text.slice(start + label.length + 1).split('\n'), (l) => FILE_LINE.exec(l)?.[1] ?? null)
    if (paths) return { text: text.slice(0, at), group: { kind: 'files', paths } }
  }
  return null
}

/**
 * `text` without its trailing reference blocks, and those blocks as groups in
 * prompt order. `fileLabels`: the attached files label in every language the
 * prompt may have been sent in (`run.attachFileLabel`).
 */
export function splitSentRefs(text: string, fileLabels: readonly string[]): { text: string; groups: SentRefGroup[] } {
  const groups: SentRefGroup[] = []
  let rest = text
  const files = splitFiles(rest, fileLabels)
  if (files) {
    rest = files.text
    groups.push(files.group)
  }
  for (;;) {
    const at = rest.lastIndexOf('\n\n')
    const group = runGroup(at < 0 ? rest : rest.slice(at + 2))
    if (!group) break
    groups.unshift(group)
    rest = at < 0 ? '' : rest.slice(0, at)
  }
  return { text: rest, groups }
}

/** The bubble's blocks: the prompt's text as `bubbleBlocks`, then one block per reference group. */
export function sentPromptBlocks(text: string, fileLabels: readonly string[]): SentPromptBlock[] {
  const { text: rest, groups } = splitSentRefs(text, fileLabels)
  return [...bubbleBlocks(rest), ...groups.map((refs) => ({ quote: false, text: '', refs }))]
}
