// Dropping History sessions on the composer (SE-17): which dragged sessions the
// draft may reference, where their `@session:<short>` tokens go, and the
// "Attach summary" fallback for when the agent cannot read sessions itself.
// A drop only inserts the same token the `@session` popup does, so the sent
// prompt names each session (title + run id) and carries no transcript text.
// Only sessions the composer's own `@` list offers (same project) are accepted.
// Relative imports only: node --test loads this file as is.
import { conversationDigest, type DigestLabels } from './conversationDigest.ts'
import { QUOTE_EXCERPT_MAX_CHARS } from './quote.ts'
import { findSessionRefs, type SessionMention, type SessionRun } from './sessionMentions.ts'
import { parseStreamLogWindow, type StreamEntry } from './streamEvents.ts'

export const SESSION_DRAG_THRESHOLD_PX = 5
/** Records per forward log read for a digest (the backend's maximum). */
export const DIGEST_PAGE_LIMIT = 500
/** Most pages a digest reads: the cut keeps the beginning, so later pages rarely matter. */
export const DIGEST_MAX_PAGES = 8
/** Longest session title a summary card names (it appears twice): a huge title must not eat the room for turns. */
export const DIGEST_TITLE_MAX = 200

export type DropRejectReason = 'referenced' | 'self' | 'unavailable' | 'other_project' | 'worker' | 'side_chat'
export const DROP_REASON_ORDER: readonly DropRejectReason[] = ['referenced', 'self', 'unavailable', 'other_project', 'worker', 'side_chat']

/** Past the press-to-drag threshold. */
export function pastDragThreshold(dx: number, dy: number): boolean {
  return Math.hypot(dx, dy) >= SESSION_DRAG_THRESHOLD_PX
}

/** The ids a press on `pressedId` drags: the selection (list order) when the row is in it, else the row alone. */
export function dragIds(pressedId: string, selectedInOrder: readonly string[]): string[] {
  return selectedInOrder.includes(pressedId) ? [...selectedInOrder] : [pressedId]
}

export interface DropContext {
  /** Every known run (`runsStore.runMeta`). */
  runs: ReadonlyMap<string, Pick<SessionRun, 'id' | 'project_id' | 'conductor_run_id'>>
  /** The composer's `projectSessions`, the list its `@` popup offers. */
  list: readonly SessionMention[]
  projectId: string
  selfId: string | null
  /** The open side chats (`useSideChatsStore().ids`). */
  sideChatIds: ReadonlySet<string>
  draft: string
}

/** The dragged ids the draft gets (drag order) and each refused one with the first reason that applies. */
export function filterDroppedSessions(
  ids: readonly string[],
  ctx: DropContext,
): { accepted: SessionMention[]; rejected: { id: string; reason: DropRejectReason }[] } {
  const referenced = new Set(findSessionRefs(ctx.draft, ctx.list).map((s) => s.id))
  const accepted: SessionMention[] = []
  const rejected: { id: string; reason: DropRejectReason }[] = []
  const reasonOf = (id: string): DropRejectReason | null => {
    if (referenced.has(id)) return 'referenced'
    if (id === ctx.selfId) return 'self'
    const run = ctx.runs.get(id)
    if (!run) return 'unavailable'
    if (run.project_id !== ctx.projectId) return 'other_project'
    if (run.conductor_run_id) return 'worker'
    if (ctx.sideChatIds.has(id)) return 'side_chat'
    return null
  }
  for (const id of ids) {
    const reason = reasonOf(id)
    // Fail closed: only what the `@` list offers goes in.
    const s = reason ? undefined : ctx.list.find((m) => m.id === id)
    if (s) {
      accepted.push(s)
      referenced.add(id)
    } else {
      rejected.push({ id, reason: reason ?? 'unavailable' })
    }
  }
  return { accepted, rejected }
}

/** The distinct reasons of a drop, in DROP_REASON_ORDER. */
export function dropReasons(rejected: readonly { reason: DropRejectReason }[]): DropRejectReason[] {
  return DROP_REASON_ORDER.filter((r) => rejected.some((x) => x.reason === r))
}

/** `text` with the tokens at `caret` (clamped to 0..length), space-separated like a popup pick; the caret after them. */
export function insertSessionTokens(text: string, caret: number, tokens: readonly string[]): { text: string; caret: number } {
  const at = Math.min(Math.max(0, caret), text.length)
  if (!tokens.length) return { text, caret: at }
  const before = text.slice(0, at)
  const after = text.slice(at)
  const lead = before && !/\s$/.test(before) ? ' ' : ''
  const trail = /^\s/.test(after) ? '' : ' '
  const inserted = lead + tokens.join(' ') + trail
  return { text: before + inserted + after, caret: at + inserted.length }
}

/**
 * A History row's "swallow the click after a drag" flag. A drag can end with no
 * pointerup (pointercancel, the window losing focus), so each press first drops
 * the listener the previous press left waiting; else it would flag the next
 * ⌘/Shift click as a drag and eat it.
 */
export function dragClickGuard(target: EventTarget) {
  let swallow = false
  let pending: (() => void) | null = null
  return {
    /** A new press; `dragged` (a possible drag) is read at the next pointerup. */
    press(dragged?: () => boolean) {
      if (pending) target.removeEventListener('pointerup', pending, { capture: true })
      pending = null
      swallow = false
      if (!dragged) return
      const onUp = () => {
        pending = null
        swallow = dragged()
      }
      pending = onUp
      target.addEventListener('pointerup', onUp, { once: true, capture: true })
    },
    /** Whether the arriving click follows a real drag; clears the flag. */
    take(): boolean {
      const s = swallow
      swallow = false
      return s
    },
  }
}

/** Click-time guard for "Attach summary": why the session can no longer be summarized here, or null. */
export function digestRefusal(
  id: string,
  list: readonly SessionMention[],
  sideChatIds: ReadonlySet<string>,
): 'side_chat' | 'unavailable' | null {
  if (sideChatIds.has(id)) return 'side_chat'
  return list.some((s) => s.id === id) ? null : 'unavailable'
}

/** The ids (once each) not already being summarized, now marked as such in `reading`. */
export function claimDigestIds(ids: readonly string[], reading: Set<string>): string[] {
  const out: string[] = []
  for (const id of ids) {
    if (reading.has(id)) continue
    reading.add(id)
    out.push(id)
  }
  return out
}

/** `title` cut to DIGEST_TITLE_MAX units with an ellipsis, never on half of a surrogate pair. */
export function clipDigestTitle(title: string): string {
  if (title.length <= DIGEST_TITLE_MAX) return title
  let cut = title.slice(0, DIGEST_TITLE_MAX - 1)
  const last = cut.charCodeAt(cut.length - 1)
  if (last >= 0xd800 && last <= 0xdbff) cut = cut.slice(0, -1)
  return `${cut}…`
}

export interface DigestCardText { head: string; cutNote: string; labels: DigestLabels }

/** Units the turns may take in a card of `limit`: what head and note leave. */
function digestRoom(text: DigestCardText, limit: number): number {
  return limit - `${text.head}\n\n`.length - `\n\n${text.cutNote}`.length
}

/**
 * The summary card's text: `head`, a blank line, the digest (+ `cutNote` when it
 * was cut or `partial`, i.e. the log was not read to its end), ≤ `limit`; null
 * when no turn finished.
 */
export function sessionDigestExcerpt(
  entries: readonly StreamEntry[],
  text: DigestCardText,
  limit = QUOTE_EXCERPT_MAX_CHARS,
  partial = false,
): string | null {
  const d = conversationDigest(entries, digestRoom(text, limit), text.labels)
  if (!d.turns) return null
  return `${text.head}\n\n${d.text}${d.truncated || partial ? `\n\n${text.cutNote}` : ''}`
}

/**
 * Forward log pages from the start until the end, a stuck cursor, `enough` or
 * `maxPages`. `enough` gets each new page once (a caller measures as it goes);
 * `complete` is true only when the log's end was read.
 */
export async function readDigestRecords(
  readPage: (after: number) => Promise<{ records: string[]; cursor: number; has_more: boolean }>,
  enough: (page: readonly string[]) => boolean,
  maxPages = DIGEST_MAX_PAGES,
): Promise<{ records: string[]; complete: boolean }> {
  const records: string[] = []
  let after = 0
  for (let i = 0; i < maxPages; i++) {
    const page = await readPage(after)
    records.push(...page.records)
    if (!page.has_more) return { records, complete: true }
    if (page.cursor <= after || enough(page.records)) break
    after = page.cursor
  }
  return { records, complete: false }
}

/**
 * A session's summary card read from its log: reading stops once the turns read
 * so far overflow the card (measured per page with the card's own labels and
 * room), and a card from a log not read to its end carries the cut note.
 */
export async function readSessionDigest(
  readPage: (after: number) => Promise<{ records: string[]; cursor: number; has_more: boolean }>,
  text: DigestCardText,
  limit = QUOTE_EXCERPT_MAX_CHARS,
  maxPages = DIGEST_MAX_PAGES,
): Promise<string | null> {
  const room = digestRoom(text, limit)
  let size = 0
  // A turn split by a page end counts on neither page: the estimate errs low, so it reads on rather than stop early.
  const { records, complete } = await readDigestRecords(readPage, (page) => {
    size += conversationDigest(parseStreamLogWindow([...page]).entries, Infinity, text.labels).text.length
    return size > room
  }, maxPages)
  return sessionDigestExcerpt(parseStreamLogWindow(records).entries, text, limit, !complete)
}
