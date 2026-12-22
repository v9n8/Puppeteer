// Where a reopened session lands. The default is the latest output: after a
// while away, or once the agent wrote more, the reader wants the new result,
// not the spot they were reading. The old spot only wins when they glanced
// away briefly and nothing changed since.
//
// "Nothing changed" is judged by a mark of the conversation's end. It must be
// the same whether the entries were built live or re-read from the log (a
// reload, the History pane), so it holds no timestamps, byte offsets or
// message ids (tool call ids stay: both engines log them unchanged), and
// skips the kinds that differ between the two (live-only error lines, the
// app's log lines, partial thinking) or that render inside a subagent's card.
import type { StreamEntry } from './streamEvents'

/** How long after leaving a session the reader may still come back to the same spot. */
export const RETURN_WINDOW_MS = 30 * 60_000
/** How many of the last marked entries make up the tail mark. */
export const TAIL_SIZE = 5

// FNV-1a 32-bit + length: short and deterministic, enough to tell texts apart.
function hash(text: string): string {
  let h = 0x811c9dc5
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i)
    h = Math.imul(h, 0x01000193)
  }
  return `${(h >>> 0).toString(16)}.${text.length}`
}

function markOf(e: StreamEntry): string | null {
  if ('sub' in e && e.sub) return null
  if (e.kind === 'tool') return `t:${e.id}:${e.result ? 1 : 0}`
  if (e.kind !== 'user' && e.kind !== 'text') return null
  // Trimmed: the live prompt keeps what was typed, the log what the backend sent (lib/promptEcho).
  const text = e.text.trim()
  if (!text) return null
  return `${e.kind === 'user' ? 'u' : 'a'}:${hash(text)}`
}

/** The last TAIL_SIZE marked entries, oldest first, joined by `|`; null when there is none. */
export function tailMark(entries: readonly StreamEntry[]): string | null {
  const marks: string[] = []
  for (let i = entries.length - 1; i >= 0 && marks.length < TAIL_SIZE; i--) {
    const m = markOf(entries[i])
    if (m) marks.push(m)
  }
  return marks.length ? marks.reverse().join('|') : null
}

export interface ReturnInput {
  /** Epoch ms the reader left the session. */
  leftAt?: number
  /** The tail mark when the reader left. */
  leftTail?: string | null
  /** The tail mark now; null when unknown. */
  tail: string | null
  /** The run waits on a permission / question — the reader must see it. */
  waiting: boolean
  now: number
}

/** Whether to put the reader back on their old spot rather than the latest output. */
export function shouldReturn(i: ReturnInput): boolean {
  if (i.waiting || i.leftAt === undefined || !Number.isFinite(i.leftAt)) return false
  const age = i.now - i.leftAt
  return age >= 0 && age <= RETURN_WINDOW_MS && !!i.tail && i.tail === i.leftTail
}
