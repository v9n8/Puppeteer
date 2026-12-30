// Quote → composer (the shared selection toolbar's Quote button, the row under a
// chat turn, and a file window through lib/quoteAppend.ts).
//
// A quote is structured data in the draft (UX-29): a card above the composer
// that knows where it came from (`DraftQuote`). Only when the message is sent
// does it become text: a markdown blockquote ahead of what the user typed
// (`composeWithQuotes`), byte for byte what `appendQuote` used to leave in the
// draft, so the model sees the same thing as before. The send also saves the
// quotes (`runs::quotes` in Rust), so the sent message shows them as numbered
// cards (`RunQuote`) that lead back to the quoted text. Kept free of Vue /
// Tauri / `@/` imports so it can be unit-tested with `node --test`.

/** Where a quote came from, shown as its first quoted line. */
export interface QuoteSource {
  path: string
  lines?: { start: number; end: number }
  /** Taken from the removed lines of a diff, numbered in the old file (TU-02). */
  side?: 'old'
}

/**
 * The source line of a file quote, as the model, the chip and the sent card all
 * read it. `(before)` is part of the prompt, so it is not translated.
 */
export function quoteSourceLabel(source: QuoteSource): string {
  const l = source.lines
  const at = !l ? source.path : l.end > l.start ? `${source.path}:${l.start}-${l.end}` : `${source.path}:${l.start}`
  return source.side === 'old' ? `${at} (before)` : at
}

/**
 * `draftText` with `quote` appended as a `> ` blockquote, a blank line between it
 * and what was already there, and a blank line after it so the caret lands below.
 * Two quotes in a row are two separate blocks: a blockquote only ends at a blank
 * line. A blank `quote` leaves the draft untouched.
 */
export function appendQuote(draftText: string, quote: string, source?: QuoteSource): string {
  // Leading/trailing blank lines would quote as empty `>` lines.
  const body = quote.replace(/\r\n?/g, '\n').replace(/^\s*\n|\s+$/g, '')
  if (!body.trim()) return draftText
  const lines = source ? [`\`${quoteSourceLabel(source)}\``, ...body.split('\n')] : body.split('\n')
  const block = lines.map((l) => (l.trim() ? `> ${l}` : '>')).join('\n')
  const head = draftText.replace(/\s+$/, '')
  return head ? `${head}\n\n${block}\n\n` : `${block}\n\n`
}

/** A run, as far as picking where a quote goes. */
export interface QuoteRunCandidate {
  id: string
  conductor_run_id?: string | null
}

/**
 * The session a quote from a file window goes to: the run that opened the file
 * while it is still in `runs`, else the project's most recently active session.
 * Workers are skipped there (they sit under their conductor). Null when the
 * project has no session, so Quote is hidden.
 */
export function pickQuoteRun<T extends QuoteRunCandidate>(
  runs: readonly T[],
  originRunId: string | null | undefined,
  activityAt: (run: T) => string,
): T | null {
  const origin = originRunId ? runs.find((r) => r.id === originRunId) : undefined
  if (origin) return origin
  let latest: T | null = null
  for (const r of runs) {
    if (r.conductor_run_id) continue
    if (!latest || activityAt(r) > activityAt(latest)) latest = r
  }
  return latest
}

// ── Structured quotes (UX-29) ───────────────────────────────────────────────

interface QuoteBase {
  /** Local to the draft: picks the card to remove / annotate. */
  id: string
  /** The quoted text, as the model gets it. */
  excerpt: string
  /** The user's remark on it, sent right below the blockquote. */
  note?: string
  /** Brought back from the session's side chat (TU-09): the card says so. Never sent. */
  origin?: 'side_chat'
}

/**
 * A quote of an assistant message of the session, anchored by the message's
 * id (`StreamEntry.mid`), never by its text: the same phrase quoted twice still
 * leads back to the occurrence that was selected. `start` / `end` are UTF-16
 * offsets into the text that block renders as (lib/quoteAnchor); equal offsets
 * mean the whole message (the Quote button under a turn).
 */
export interface EntryQuote extends QuoteBase {
  kind: 'entry'
  run_id: string
  source_entry_id: string
  block_index: number
  start: number
  end: number
}

/**
 * A quote of one of the user's own prompts of the session (UX-145). A prompt
 * record has no id, so it is anchored like a bookmark: by the byte offset of
 * its record in the run log. `start` / `end` are UTF-16 offsets into the text
 * its bubble renders as (lib/quoteAnchor).
 */
export interface PromptQuote extends QuoteBase {
  kind: 'prompt'
  run_id: string
  prompt_offset: number
  start: number
  end: number
}

/** A selection in a file window (D1-06). */
export interface FileQuote extends QuoteBase {
  kind: 'file'
  path: string
  lines?: { start: number; end: number }
  side?: 'old'
}

/** Nothing to go back to: a question bubble, a message without an id. */
export interface TextQuote extends QuoteBase {
  kind: 'text'
}

export type DraftQuote = EntryQuote | PromptQuote | FileQuote | TextQuote

/** Where a selection or a turn sits in the session's log (lib/quoteAnchor). */
export interface QuoteAnchorRef {
  entryId: string
  block: number
  start: number
  end: number
}

/** A note that is missing, empty or whitespace only: a quote needs a real one (UX-176). */
export function isBlankNote(note?: string | null): boolean {
  return !note?.trim()
}

/** Longest excerpt a quote card keeps: the backend clips longer ones (`EXCERPT_MAX_CHARS`, runs/quotes.rs). */
export const QUOTE_EXCERPT_MAX_CHARS = 20_000

// A blank note is no note: the card's note field stays empty.
const noteField = (note: string | undefined) => (isBlankNote(note) ? {} : { note })

/** A new quote for the draft: anchored to a message of `runId`, or plain; `note` typed in the Quote popover. */
export function entryOrTextQuote(
  id: string,
  excerpt: string,
  runId: string | null,
  anchor: QuoteAnchorRef | null | undefined,
  note?: string,
): DraftQuote {
  if (runId && anchor && anchor.entryId) {
    return {
      id, kind: 'entry', excerpt, run_id: runId, source_entry_id: anchor.entryId,
      block_index: anchor.block, start: anchor.start, end: anchor.end, ...noteField(note),
    }
  }
  return { id, kind: 'text', excerpt, ...noteField(note) }
}

/** `draft` with `q` as its last quote card (a new copy); a blank excerpt leaves it as it was. */
export function draftWithQuote<D extends { quotes?: DraftQuote[] }>(draft: D, q: DraftQuote): D {
  if (!q.excerpt.trim()) return draft
  return { ...draft, quotes: [...(draft.quotes ?? []), q] }
}

/** A new quote of a prompt of `runId` whose log record starts at byte `promptOffset`. */
export function promptQuote(
  id: string,
  excerpt: string,
  runId: string,
  promptOffset: number,
  range: { start: number; end: number },
  note?: string,
): PromptQuote {
  return {
    id, kind: 'prompt', excerpt, run_id: runId, prompt_offset: promptOffset, start: range.start, end: range.end,
    ...noteField(note),
  }
}

export function fileQuote(id: string, excerpt: string, source: QuoteSource, note?: string): FileQuote {
  return {
    id, kind: 'file', excerpt, path: source.path, ...(source.lines ? { lines: { ...source.lines } } : {}),
    ...(source.side === 'old' ? { side: 'old' as const } : {}), ...noteField(note),
  }
}

/** The fields the blockquote is written from. */
type SerializableQuote = Pick<DraftQuote, 'excerpt' | 'note'> & { path?: string; lines?: QuoteSource['lines']; side?: 'old' }

/**
 * The quotes as they go to the model: one blockquote each (a file quote's
 * source as its first line), its note as a paragraph below it, each followed
 * by a blank line. Without notes this is exactly what `appendQuote` built up
 * in the draft before UX-29.
 */
export function serializeQuotes(quotes: readonly SerializableQuote[]): string {
  let out = ''
  for (const q of quotes) {
    const source = q.path ? { path: q.path, ...(q.lines ? { lines: q.lines } : {}), ...(q.side ? { side: q.side } : {}) } : undefined
    const next = appendQuote(out, q.excerpt, source)
    if (next === out) continue
    out = next
    const note = q.note?.trim()
    if (note) out = `${out}${note}\n\n`
  }
  return out
}

/** The prompt text: the quotes, then what the user typed. Trailing blanks dropped, as the send trims. */
export function composeWithQuotes(quotes: readonly SerializableQuote[], text: string): string {
  const prefix = serializeQuotes(quotes)
  return prefix ? `${prefix}${text}`.replace(/\s+$/, '') : text
}

/**
 * What the user typed in a sent prompt, without the quotes `prefix`
 * (`serializeQuotes`) it starts with. Null when it doesn't start with them
 * (the prompt was changed on the way, e.g. a log rebuilt from a transcript).
 */
export function stripQuotePrefix(text: string, prefix: string): string | null {
  if (!prefix) return text
  if (text.startsWith(prefix)) return text.slice(prefix.length)
  return text === prefix.replace(/\s+$/, '') ? '' : null
}

/** One quote of a sent prompt, as `list_run_quotes` returns it. */
export interface RunQuote {
  id: string
  run_id: string
  /** The prompt it belongs to: `quote_set` on the prompt's log record. */
  quote_set: string
  position: number
  kind: 'entry' | 'prompt' | 'file' | 'text'
  source_run_id: string | null
  source_entry_id: string | null
  block_index: number | null
  start_offset: number | null
  end_offset: number | null
  path: string | null
  line_start: number | null
  line_end: number | null
  /** A file quote from the removed lines of a diff (TU-02); null otherwise. */
  side: 'old' | null
  /** A prompt quote's anchor: the byte offset of the quoted prompt's record (UX-145). */
  prompt_offset: number | null
  excerpt: string
  note: string
  created_at: string
  /** Byte offset of the quoted message's (or prompt's) record in the run log now; null = gone. */
  source_offset: number | null
  /** Just sent from here, its source on screen: not read back from the log yet. */
  pending?: boolean
}

/** The quotes a draft hands the send (`send_user_message`'s `quotes`). */
export interface QuoteInput {
  kind: DraftQuote['kind']
  source_run_id?: string
  source_entry_id?: string
  block_index?: number
  start_offset?: number
  end_offset?: number
  path?: string
  line_start?: number
  line_end?: number
  side?: 'old'
  prompt_offset?: number
  excerpt: string
  note: string
}

export function quoteInput(q: DraftQuote): QuoteInput {
  const note = q.note?.trim() ?? ''
  if (q.kind === 'entry') {
    return {
      kind: 'entry', source_run_id: q.run_id, source_entry_id: q.source_entry_id, block_index: q.block_index,
      start_offset: q.start, end_offset: q.end, excerpt: q.excerpt, note,
    }
  }
  if (q.kind === 'prompt') {
    return {
      kind: 'prompt', source_run_id: q.run_id, prompt_offset: q.prompt_offset,
      start_offset: q.start, end_offset: q.end, excerpt: q.excerpt, note,
    }
  }
  if (q.kind === 'file') {
    return {
      kind: 'file', path: q.path, ...(q.lines ? { line_start: q.lines.start, line_end: q.lines.end } : {}),
      ...(q.side ? { side: q.side } : {}), excerpt: q.excerpt, note,
    }
  }
  return { kind: 'text', excerpt: q.excerpt, note }
}

/** A sent quote back as a draft quote (fresh `id`). */
export function draftQuoteOf(q: RunQuote, id: string): DraftQuote {
  const base = { id, excerpt: q.excerpt, ...(q.note ? { note: q.note } : {}) }
  if (q.kind === 'entry' && q.source_entry_id) {
    return {
      ...base, kind: 'entry', run_id: q.source_run_id ?? q.run_id, source_entry_id: q.source_entry_id,
      block_index: q.block_index ?? 0, start: q.start_offset ?? 0, end: q.end_offset ?? 0,
    }
  }
  if (q.kind === 'prompt' && q.prompt_offset != null) {
    return {
      ...base, kind: 'prompt', run_id: q.source_run_id ?? q.run_id, prompt_offset: q.prompt_offset,
      start: q.start_offset ?? 0, end: q.end_offset ?? 0,
    }
  }
  if (q.kind === 'file' && q.path) {
    const lines = q.line_start != null ? { start: q.line_start, end: q.line_end ?? q.line_start } : undefined
    // The side is part of the rebuilt prefix: without it the sent cards would not match the prompt.
    return { ...base, kind: 'file', path: q.path, ...(lines ? { lines } : {}), ...(q.side === 'old' ? { side: 'old' as const } : {}) }
  }
  return { ...base, kind: 'text' }
}

/**
 * A sent prompt back as a draft (UX-30 "Edit and resend"): the text the user
 * typed and its quotes as cards. When the text no longer starts with them, the
 * quotes stay inside the text instead, so nothing is sent twice.
 */
export function draftFromSentPrompt(
  text: string,
  quotes: readonly RunQuote[],
  newId: () => string,
): { text: string; quotes: DraftQuote[] } {
  const ordered = [...quotes].sort((a, b) => a.position - b.position)
  const drafts = ordered.map((q) => draftQuoteOf(q, newId()))
  const typed = stripQuotePrefix(text, serializeQuotes(drafts))
  return typed === null ? { text, quotes: [] } : { text: typed, quotes: drafts }
}

/** A sent quote's card: whether clicking it leads anywhere. */
export interface QuoteCard {
  quote: RunQuote
  /** An entry or prompt quote whose source is still in the log, or a file quote. */
  jumpable: boolean
  /** No link by rule (the side chat's log), not a missing source: not shown as gone. */
  linkless?: boolean
}

/** One prompt's quotes as the message bubble shows them. */
export interface QuoteSetView {
  cards: QuoteCard[]
  /** The blockquote text they went out as: dropped from the bubble's text. */
  prefix: string
}

/** A run's sent quotes, grouped by the prompt that carried them. */
export function quoteSetViews(rows: readonly RunQuote[]): Map<string, QuoteSetView> {
  const sets = new Map<string, RunQuote[]>()
  for (const q of rows) {
    const list = sets.get(q.quote_set)
    if (list) list.push(q)
    else sets.set(q.quote_set, [q])
  }
  const views = new Map<string, QuoteSetView>()
  for (const [set, list] of sets) {
    list.sort((a, b) => a.position - b.position)
    const cards = list.map((quote) => ({
      quote,
      jumpable: quote.kind === 'file'
        ? !!quote.path
        : quote.kind === 'prompt'
          ? quote.prompt_offset !== null && quote.source_offset !== null
          : quote.kind === 'entry' && !!quote.source_entry_id && (quote.source_offset !== null || !!quote.pending),
    }))
    views.set(set, { cards, prefix: serializeQuotes(list.map((q) => draftQuoteOf(q, q.id))) })
  }
  return views
}

/**
 * The cards' notes read back from the prompt they went out in, and the text
 * typed after them. A row keeps its note cut at a cap (2 000 chars before
 * UX-91), but the prompt carries it whole: the stored note only has to open
 * the one in the text, which runs up to the next quote's blockquote. The last
 * note has no such mark: a blank line right after the stored part ends it
 * (kept whole); else, cut short, it runs to the text's last blank line, so
 * what was typed below still shows as text (a note with a blank line there
 * gives its last paragraph to the text instead). Null when the text doesn't
 * hold the quotes in order.
 */
function notesFromText(text: string, cards: readonly QuoteCard[]): { notes: string[]; typed: string } | null {
  // The send trimmed the end of the text, which may have been a quote's own blank line.
  const sent = `${text}\n\n`
  const heads = cards.map((c) => serializeQuotes([{ ...draftQuoteOf(c.quote, c.quote.id), note: undefined }]))
  const lastBlank = text.lastIndexOf('\n\n')
  const notes: string[] = []
  let at = 0
  for (let i = 0; i < heads.length; i++) {
    if (!heads[i] || !sent.startsWith(heads[i], at)) return null
    at += heads[i].length
    const stored = cards[i].quote.note
    if (!stored) {
      notes.push('')
      continue
    }
    if (!sent.startsWith(stored, at)) return null
    const cutAt = at + stored.length
    const end = i + 1 < heads.length
      ? sent.indexOf(`\n\n${heads[i + 1]}`, cutAt)
      : sent.startsWith('\n\n', cutAt) ? cutAt : lastBlank >= cutAt ? lastBlank : text.length
    if (end < 0) return null
    notes.push(sent.slice(at, end))
    at = end + 2
  }
  return { notes, typed: sent.slice(at).replace(/\s+$/, '') }
}

/**
 * What a sent prompt's bubble shows: its quote cards and the text typed after
 * them. A note cut short in its row is read back whole from the text. When
 * the text doesn't hold the quotes at all (a log rebuilt from a transcript),
 * the text alone, without cards, so the quotes never show twice.
 */
export function sentBubbleView(text: string, set: QuoteSetView | null | undefined): { cards: QuoteCard[]; text: string } {
  if (!set) return { cards: [], text }
  const typed = stripQuotePrefix(text, set.prefix)
  if (typed !== null) return { cards: set.cards, text: typed }
  const read = notesFromText(text, set.cards)
  if (!read) return { cards: [], text }
  const cards = set.cards.map((c, i) => (c.quote.note === read.notes[i] ? c : { ...c, quote: { ...c.quote, note: read.notes[i] } }))
  return { cards, text: read.typed }
}

/** The quotes of a stored draft or queued message, keeping only well-formed ones. */
export function sanitizeDraftQuotes(raw: unknown): DraftQuote[] {
  if (!Array.isArray(raw)) return []
  const out: DraftQuote[] = []
  const int = (v: unknown): v is number => typeof v === 'number' && Number.isInteger(v) && v >= 0
  for (const r of raw) {
    if (!r || typeof r !== 'object') continue
    const q = r as Record<string, unknown>
    if (typeof q.id !== 'string' || !q.id || typeof q.excerpt !== 'string' || !q.excerpt.trim()) continue
    const base = {
      id: q.id, excerpt: q.excerpt, ...(typeof q.note === 'string' && q.note ? { note: q.note } : {}),
      // A card brought back from the side chat keeps its label and its jump to the side chat after a reload.
      ...(q.origin === 'side_chat' ? { origin: 'side_chat' as const } : {}),
    }
    if (q.kind === 'entry' && typeof q.run_id === 'string' && typeof q.source_entry_id === 'string' && q.source_entry_id
      && int(q.block_index) && int(q.start) && int(q.end) && q.end >= q.start) {
      out.push({
        ...base, kind: 'entry', run_id: q.run_id, source_entry_id: q.source_entry_id,
        block_index: q.block_index, start: q.start, end: q.end,
      })
    } else if (q.kind === 'prompt' && typeof q.run_id === 'string' && q.run_id && int(q.prompt_offset)
      && int(q.start) && int(q.end) && q.end > q.start) {
      out.push({
        ...base, kind: 'prompt', run_id: q.run_id, prompt_offset: q.prompt_offset, start: q.start, end: q.end,
      })
    } else if (q.kind === 'file' && typeof q.path === 'string' && q.path) {
      const l = q.lines as Record<string, unknown> | undefined
      const lines = l && int(l.start) && int(l.end) ? { start: l.start, end: l.end } : undefined
      out.push({ ...base, kind: 'file', path: q.path, ...(lines ? { lines } : {}), ...(q.side === 'old' ? { side: 'old' as const } : {}) })
    } else if (q.kind === 'text') {
      out.push({ ...base, kind: 'text' })
    }
  }
  return out
}

/**
 * The quotes of a prompt just sent from this window, as cards before the log
 * is read back: the source of an entry quote is on screen (it was just
 * selected), so it counts as there. A quoted prompt's record is in the log
 * already (its offset came from a scan of it).
 */
export function pendingRunQuotes(runId: string, quoteSet: string, quotes: readonly DraftQuote[]): RunQuote[] {
  return quotes.map((q, position) => {
    const i = quoteInput(q)
    return {
      id: q.id, run_id: runId, quote_set: quoteSet, position, kind: i.kind,
      source_run_id: i.source_run_id ?? null, source_entry_id: i.source_entry_id ?? null,
      block_index: i.block_index ?? null, start_offset: i.start_offset ?? null, end_offset: i.end_offset ?? null,
      path: i.path ?? null, line_start: i.line_start ?? null, line_end: i.line_end ?? null, side: i.side ?? null,
      prompt_offset: i.prompt_offset ?? null, excerpt: i.excerpt, note: i.note, created_at: '',
      source_offset: i.kind === 'prompt' ? i.prompt_offset ?? null : null, pending: i.kind === 'entry',
    }
  })
}

/**
 * The side chats a quote brought back from one can lead to: none in a session
 * window (no panel there), unknown until the panel's tabs are listed, else the
 * open ones by run id.
 */
export type QuoteSideChats =
  | { status: 'popout' }
  | { status: 'unlisted' }
  | { status: 'listed'; ids: ReadonlySet<string> }

/** Where clicking a quote card above the composer leads (UR-29). */
export type DraftQuoteLink =
  | { to: 'message'; quote: RunQuote }
  | { to: 'sideChat'; sideRunId: string; quote: RunQuote }
  | { to: 'file'; path: string; line: number | null }
  | { to: 'none'; reason: 'gone' | 'popout' | null }

/**
 * A draft quote has no log offset yet: it leads to its message when that is on
 * screen, or while more history is loadable (`moreLoadable`; the jump asks the
 * log where the message starts). Otherwise it is gone (cut by a rewind, from
 * another session). A plain text quote leads nowhere and needs no reason. A
 * quote brought back from the side chat leads to its side chat's tab while one
 * is open (`sideChats`).
 */
export function draftQuoteLink(
  q: DraftQuote,
  onScreen: (entryId: string) => boolean,
  moreLoadable: boolean,
  sideChats: QuoteSideChats = { status: 'popout' },
): DraftQuoteLink {
  // Old-side numbers are not lines of the file as it is now: open it at the top.
  if (q.kind === 'file') return { to: 'file', path: q.path, line: q.side === 'old' ? null : q.lines?.start ?? null }
  if (q.kind === 'text') return { to: 'none', reason: null }
  // Loaded on the jump when not on screen, like a prompt picked in the navigator.
  if (q.kind === 'prompt') return { to: 'message', quote: pendingRunQuotes(q.run_id, '', [q])[0] }
  if (q.origin === 'side_chat') {
    if (sideChats.status === 'popout') return { to: 'none', reason: 'popout' }
    if (sideChats.status === 'listed' && !sideChats.ids.has(q.run_id)) return { to: 'none', reason: 'gone' }
    return { to: 'sideChat', sideRunId: q.run_id, quote: pendingRunQuotes(q.run_id, '', [q])[0] }
  }
  if (onScreen(q.source_entry_id) || moreLoadable) return { to: 'message', quote: pendingRunQuotes(q.run_id, '', [q])[0] }
  return { to: 'none', reason: 'gone' }
}
