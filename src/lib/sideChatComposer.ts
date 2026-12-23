// The side chat's composer (SE-10): where its draft is kept, which slash
// commands it hides or refuses, and the message a send hands useSideChat.
// The prompt is built as the main composer builds it (outgoingPrompt), so a
// side chat reads quotes, references and attached files the same way.
// Relative `.ts` imports, for node --test (sideChat.ts's own need its resolver hook).
import { outgoingPrompt } from './outgoingPrompt.ts'
import { draftAfterSend } from './sideChat.ts'
import { quoteInput, type DraftQuote, type QuoteInput } from './quote.ts'
import { SIDE_CHAT_SLASH, codexUnsupportedSlash, puppeteerOwnedSlash, sideChatSlash } from './slashCommand.ts'
import type { ImageAttachment } from './streamEvents.ts'

/** A side chat message as it goes out (or waits for the main turn): `text` as typed, `prompt` as sent. */
export interface SideChatOutgoing {
  text: string
  prompt: string
  images: ImageAttachment[]
  quotes?: { set: string; items: QuoteInput[] }
}

const DRAFT_PREFIX = 'side-chat:'

/** chatDrafts key of a side chat tab's composer: never a run id, so the main composer and its queue never read it. */
export function sideChatDraftKey(tabId: string): string {
  return `${DRAFT_PREFIX}${tabId}`
}

/**
 * The draft key of a side chat tab: its side chat's id once the fork is made
 * (a restored tab has the same, so the draft survives a restart), the tab's own
 * key while it is made.
 */
export function sideChatTabDraftKey(tab: { key: string; side: { id: string } | null }): string {
  return sideChatDraftKey(tab.side?.id ?? tab.key)
}

/** Where a tab's draft moves once its fork returns: tab key → side chat id; null when they are one (a restored tab). */
export function sideChatDraftMove(tabKey: string, sideId: string): { from: string; to: string } | null {
  return tabKey === sideId ? null : { from: sideChatDraftKey(tabKey), to: sideChatDraftKey(sideId) }
}

/** The side chat or tab ids that `keys` (chatDrafts keys) hold side chat drafts for. */
export function sideChatDraftIds(keys: readonly string[]): string[] {
  return keys.filter((key) => key.startsWith(DRAFT_PREFIX)).map((key) => key.slice(DRAFT_PREFIX.length))
}

/**
 * The side chat drafts to drop: those whose side chat is no longer a run
 * (purged with its session) and is not a tab here now (`live`: tab keys and
 * side chat ids of the panels in memory; a tab still forking has no run yet).
 */
export function sideChatOrphanDraftKeys(
  keys: readonly string[], existing: readonly string[], live: ReadonlySet<string>,
): string[] {
  const keep = new Set(existing)
  return sideChatDraftIds(keys).filter((id) => !keep.has(id) && !live.has(id)).map(sideChatDraftKey)
}

/** Palette names the side chat hides: `btw` (already here), `model` / `effort` (its own picker sets them). */
export function sideChatHidesSlash(name: string): boolean {
  return name === SIDE_CHAT_SLASH || puppeteerOwnedSlash(`/${name}`) !== null
}

/**
 * What Send does with the typed text: `/btw <q>` asks `q` here, `/btw` alone
 * sends nothing; `/model`, `/effort` and the Claude commands Codex cannot run
 * are refused with a message key (the draft stays). The rest goes as typed.
 */
export function sideChatSlashAction(text: string, engine: string):
  | { kind: 'send'; text: string }
  | { kind: 'keep' }
  | { kind: 'refuse'; key: string; params: Record<string, string> } {
  const btw = sideChatSlash(text)
  // The question goes through the same checks: `/btw /usage` on Codex is refused like `/usage`.
  if (btw) return btw.question ? sideChatSlashAction(btw.question, engine) : { kind: 'keep' }
  const owned = puppeteerOwnedSlash(text)
  if (owned) return { kind: 'refuse', key: 'run.sideChat.ownedSlash', params: { cmd: owned } }
  const unsupported = codexUnsupportedSlash(engine, text)
  if (unsupported) return { kind: 'refuse', key: 'run.codexSlashUnsupported', params: { cmd: unsupported } }
  return { kind: 'send', text }
}

/** The message for useSideChat.send: the main composer's prompt, and the quotes as a set when there are any. */
export function sideChatOutgoing(
  draft: { text: string; images: ImageAttachment[]; filePaths: readonly string[]; quotes: readonly DraftQuote[] },
  fileLabel: string,
  refBlocks: readonly string[],
  quoteSetId: string,
): SideChatOutgoing {
  const prompt = outgoingPrompt(draft, fileLabel, refBlocks)
  const msg: SideChatOutgoing = { text: draft.text, prompt, images: draft.images }
  if (draft.quotes.length) msg.quotes = { set: quoteSetId, items: draft.quotes.map(quoteInput) }
  return msg
}

/** A draft as chatDrafts stores it. */
export interface SideChatStoredDraft {
  text: string
  images: ImageAttachment[]
  files: { name: string; path: string }[]
  quotes?: DraftQuote[]
}

/** A message as its composer sent it: what a send that did not go out gives back. */
export interface SideChatSentDraft {
  text: string
  images: ImageAttachment[]
  filePaths: readonly string[]
  quotes: readonly DraftQuote[]
}

/**
 * The stored draft once a send did not go out after its composer went away
 * (session switch, panel hidden while it resumed): the message back in front
 * of what the key holds now, so the next composer on that tab shows it.
 */
export function sideChatDraftBack(stored: SideChatStoredDraft, sent: SideChatSentDraft): SideChatStoredDraft {
  const sentFiles = sent.filePaths.map((path) => ({ name: path.split(/[/\\]/).pop() || path, path }))
  const files = [...sentFiles, ...stored.files.filter((f) => !sent.filePaths.includes(f.path))]
  const quotes = [...sent.quotes, ...(stored.quotes ?? [])]
  return {
    text: draftAfterSend(sent.text, false, stored.text),
    images: [...sent.images, ...stored.images],
    files,
    ...(quotes.length ? { quotes } : {}),
  }
}

interface LiveSideChatComposer {
  key: () => string
  restore: (sent: SideChatSentDraft) => void
}

// The side chat composers on screen (one per window today, with its tab's key).
const liveComposers = new Set<LiveSideChatComposer>()

/** A side chat composer on screen, for giveBackSideChatDraft; returns its unregister (call on unmount). */
export function registerSideChatComposer(composer: LiveSideChatComposer): () => void {
  liveComposers.add(composer)
  return () => {
    liveComposers.delete(composer)
  }
}

/**
 * A send that did not go out, handed back: into the composer on screen for
 * `key` (the one that sent it, or a new one after a switch away and back while
 * the send was in flight, which loaded the emptied draft), else into the stored
 * draft. Never both, so a later keystroke cannot write over it.
 */
export function giveBackSideChatDraft(
  key: string,
  sent: SideChatSentDraft,
  drafts: { get: (key: string) => SideChatStoredDraft; set: (key: string, draft: SideChatStoredDraft) => void },
): 'composer' | 'store' {
  for (const composer of liveComposers) {
    if (composer.key() !== key) continue
    composer.restore(sent)
    return 'composer'
  }
  drafts.set(key, sideChatDraftBack(drafts.get(key), sent))
  return 'store'
}

/** `held` once a held send settled: kept whole (images too) when it did not go out and nothing else was held meanwhile. */
export function sideChatHeldAfter(
  sent: SideChatOutgoing,
  delivered: boolean,
  heldNow: SideChatOutgoing | null,
): SideChatOutgoing | null {
  return delivered ? heldNow : heldNow ?? sent
}

/** Attribute of the side chat panel: an OS file drop over it belongs to the side chat's composer. */
export const SIDE_CHAT_DROP_ATTR = 'data-side-chat-drop'

/** Whether a drop point (CSS px, `nativeDropPoint`) is over the side chat panel. */
export function overSideChat(x: number, y: number): boolean {
  return !!document.elementFromPoint(x, y)?.closest(`[${SIDE_CHAT_DROP_ATTR}]`)
}
