// Quote from a window without a composer (the file pop-out) into a session's
// draft, as the `quote:append` event.
//
// Each webview has its own chatDrafts store, mirrored to localStorage, so two
// windows taking the same quote would double it or clobber each other's copy.
// The sender therefore names ONE writer: the run's session pop-out when it is
// open (it shows that run's composer), else the main window. Every window
// listens (installQuoteAppend, from main.ts); only the named one writes. The
// side chat window (SE-41) sends its "Quote to main session" cards the same
// way, as `quote:append-draft` with the card already built.
//
// FE-only: the event goes through `plugin:event|emit`.
import { WebviewWindow, getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { emit, listen } from '@tauri-apps/api/event'
import { draftWithQuote, fileQuote, type DraftQuote, type QuoteSource } from '@/lib/quote'
import { sessionWindowLabel } from '@/lib/sessionWindow'
import { useChatDraftsStore } from '@/stores/chatDrafts'

export const QUOTE_APPEND = 'quote:append'

export interface QuoteAppend {
  runId: string
  text: string
  source: QuoteSource
  /** Typed in the file window's Quote popover (UX-46). */
  note?: string
  /** Focus the composer: the quote was taken in the composer's own window (a file tab, RT-19). */
  focus?: boolean
  /** Label of the one window that writes it. */
  writer: string
}

/** A card built in another window (the side chat window's "Quote to main session", SE-41), for one writer. */
export const DRAFT_QUOTE_APPEND = 'quote:append-draft'

export interface DraftQuoteAppend {
  runId: string
  quote: DraftQuote
  focus?: boolean
  /** Label of the one window that writes it. */
  writer: string
}

/** A composer on screen: takes the quotes for the run it shows. */
export interface QuoteComposer {
  runId: () => string | null
  append: (text: string, source: QuoteSource, note?: string, focus?: boolean) => void
  /** A quote built elsewhere in this window (a side chat's "Quote to main session", TU-09). */
  add?: (q: DraftQuote) => void
  /** Focus its textarea (a side chat tab added to the composer, SE-09). */
  focus?: () => void
}

const composers = new Set<QuoteComposer>()

/** Route quotes for the composer's run into it while it lives. Returns the unregister. */
export function registerQuoteComposer(composer: QuoteComposer): () => void {
  composers.add(composer)
  return () => {
    composers.delete(composer)
  }
}

/** A composer of this webview shows `runId`: it sends that run's due queue itself (UX-172). */
export function composerShowsRun(runId: string): boolean {
  return [...composers].some((c) => c.runId() === runId)
}

/** Add a file window's quote to a run's stored draft (no composer is showing it), as a card. */
export function appendQuoteToDraft(runId: string, text: string, source: QuoteSource, note?: string) {
  if (!text.trim()) return
  const drafts = useChatDraftsStore()
  drafts.set(runId, draftWithQuote(drafts.get(runId), fileQuote(crypto.randomUUID(), text, source, note)))
}

/**
 * Add `q` to `runId`'s composer when this window shows it, else to its stored
 * draft. Same window only: the side chat panel sits beside its main composer.
 * `focus` puts the caret in that composer (a stored draft has none to focus).
 */
export function appendDraftQuote(runId: string, q: DraftQuote, focus = false) {
  const composer = [...composers].find((c) => c.runId() === runId && c.add)
  if (composer?.add) {
    composer.add(q)
    if (focus) composer.focus?.()
    return
  }
  if (!q.excerpt.trim()) return
  const drafts = useChatDraftsStore()
  drafts.set(runId, draftWithQuote(drafts.get(runId), q))
}

/**
 * The one window that writes a run's composer state: its session pop-out when
 * open, else the main window. The message queue (UX-25) sends from it too.
 */
export async function composerWindowLabel(runId: string): Promise<string> {
  const session = sessionWindowLabel(runId)
  return (await WebviewWindow.getByLabel(session)) ? session : 'main'
}

export async function sendQuote(runId: string, text: string, source: QuoteSource, note?: string, focus = false): Promise<void> {
  const writer = await composerWindowLabel(runId)
  await emit(QUOTE_APPEND, { runId, text, source, note, focus, writer } satisfies QuoteAppend)
}

/** `appendDraftQuote` in the window that writes `runId`'s composer (`composerWindowLabel`). */
export async function sendDraftQuote(runId: string, quote: DraftQuote, focus = false): Promise<void> {
  const writer = await composerWindowLabel(runId)
  await emit(DRAFT_QUOTE_APPEND, { runId, quote, focus, writer } satisfies DraftQuoteAppend)
}

/** Listen for quotes this window is the writer of. Once per webview, after Pinia. */
export async function installQuoteAppend(): Promise<void> {
  try {
    const me = getCurrentWebviewWindow().label
    await listen<QuoteAppend>(QUOTE_APPEND, ({ payload: q }) => {
      if (q?.writer !== me || !q.runId) return
      const composer = [...composers].find((c) => c.runId() === q.runId)
      if (composer) composer.append(q.text, q.source, q.note, q.focus)
      else appendQuoteToDraft(q.runId, q.text, q.source, q.note)
    })
    await listen<DraftQuoteAppend>(DRAFT_QUOTE_APPEND, ({ payload: q }) => {
      if (q?.writer !== me || !q.runId || !q.quote) return
      appendDraftQuote(q.runId, q.quote, q.focus)
    })
  } catch {
    /* running outside the Tauri shell */
  }
}
