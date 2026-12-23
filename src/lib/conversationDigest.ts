// A conversation as plain questions and answers: each finished turn's prompt
// and the agent's final top-level answer, without tool steps, thinking or
// sub-agent output. Shared by the side chat's "add to the session" (SE-09) and
// the dragged session's "Attach summary" (SE-17), so both engines' logs are
// read the same way: Codex marks its answer (`phase: 'final_answer'`), Claude's
// is the text after the turn's last tool call.
// Pure, type-only import: node --test loads this file as is.
import type { StreamEntry } from './streamEvents'

export interface DigestLabels { question: string; answer: string }
export interface DigestTurn { question: string; answer: string }
export interface ConversationDigest { text: string; turns: number; truncated: boolean }

export const DIGEST_LABELS_EN: DigestLabels = { question: 'Question', answer: 'Answer' }

interface OpenTurn { question: string; entries: StreamEntry[] }

const isTopText = (e: StreamEntry): e is Extract<StreamEntry, { kind: 'text' }> =>
  e.kind === 'text' && !e.sub && !e.streaming && !e.question && !!e.text.trim()

const joinTexts = (texts: readonly StreamEntry[]) =>
  texts.map((e) => (e.kind === 'text' ? e.text.trim() : '')).join('\n\n')

// A turn is finished when the engine said so (`result`, a mirrored log's
// turn-end mark, a cut mark); the last turn without any is still running.
const ended = (entries: readonly StreamEntry[]) =>
  entries.some((e) => e.kind === 'result' || e.kind === 'turn_cut' || e.turnEndAt !== undefined)

function answerOf(entries: readonly StreamEntry[]): string {
  const finals = entries.filter((e) => isTopText(e) && e.phase === 'final_answer')
  if (finals.length) return joinTexts(finals).trim()
  let lastTool = -1
  entries.forEach((e, i) => {
    if (e.kind === 'tool' && !e.sub) lastTool = i
  })
  const trailing = entries.slice(lastTool + 1).filter(isTopText)
  if (trailing.length) return joinTexts(trailing).trim()
  const result = [...entries].reverse().find((e) => e.kind === 'result')
  return result?.kind === 'result' && result.is_error === false ? (result.text ?? '').trim() : ''
}

/** The finished turns of a log, each as the user's prompt + the agent's final top-level answer. */
export function conversationTurns(entries: readonly StreamEntry[]): DigestTurn[] {
  const open: OpenTurn[] = []
  for (const e of entries) {
    const current = open[open.length - 1]
    if (e.kind === 'user' && !e.steer) {
      open.push({ question: e.text.trim(), entries: [] })
    } else if (e.kind === 'user') {
      // A steer has no turn of its own: it adds to the question it was sent into.
      const steer = e.text.trim()
      if (current && steer) current.question = current.question ? `${current.question}\n\n${steer}` : steer
    } else if (current) {
      current.entries.push(e)
    }
  }
  const out: DigestTurn[] = []
  open.forEach((t, i) => {
    if (i === open.length - 1 && !ended(t.entries)) return
    const answer = answerOf(t.entries)
    if (answer) out.push({ question: t.question, answer })
  })
  return out
}

/** Those turns as one text of at most `limit` UTF-16 units. */
export function conversationDigest(
  entries: readonly StreamEntry[],
  limit: number,
  labels: DigestLabels = DIGEST_LABELS_EN,
): ConversationDigest {
  const turns = conversationTurns(entries)
  if (!turns.length) return { text: '', turns: 0, truncated: false }
  const blocks = turns.map((t) => `**${labels.question}:** ${t.question}\n\n**${labels.answer}:** ${t.answer}`)
  const full = blocks.join('\n\n')
  if (full.length <= limit) return { text: full, turns: blocks.length, truncated: false }
  // Keep the beginning; never end on half of a surrogate pair.
  let cut = full.slice(0, Math.max(0, limit))
  const last = cut.charCodeAt(cut.length - 1)
  if (last >= 0xd800 && last <= 0xdbff) cut = cut.slice(0, -1)
  let start = 0
  let kept = 0
  for (const b of blocks) {
    if (start < cut.length) kept++
    start += b.length + 2
  }
  return { text: cut.trimEnd(), turns: kept, truncated: true }
}
