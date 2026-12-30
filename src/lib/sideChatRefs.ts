// A side chat referenced from its main session's composer (SE-40): the `@`
// popup offers the session's own side chats, and the side chats join the
// session list here, so the prompt's block resolves them as any session;
// `sideOf` marks them (lib/sessionMentions). The reference is a chip beside the
// attachments (SE-46, lib/draftSideChats); a `@session:` token naming a side
// chat comes only from an old draft, a paste or typing, and becomes a chip
// (`liftSideChatTokens`).
// Relative imports only: node --test loads this file as is.
import { TRAILING_PUNCT } from './fileLinks.ts'
import { findSessionRefs, sessionOf, sessionReferenceBlocks, shortIds, type SessionMention } from './sessionMentions.ts'
import { sideChatDisplayTitle } from './sideChatPromptTitle.ts'

/** A side chat of the main session a reference may name (the backend's `side_chat_refs`). */
export interface SideChatRef {
  id: string
  /** Byte offset of its log where its own turns start. */
  from: number
  /** The first prompt of its own turns: its title while unnamed. '' = one with no text; null before any. */
  prompt: string | null
  /** The user's name for it (rename, SE-60); null: titled from `prompt`. */
  title: string | null
  /** Closed: the reference still reads, its tab is gone. */
  archived: boolean
}

/** Live tabs of the main session's panel first (their prompt is current), then listed rows no tab shows. */
export function sideChatRefSources(
  tabs: readonly { side: { id: string; from: number; prompt: string | null; title?: string | null } | null }[],
  listed: readonly SideChatRef[],
): SideChatRef[] {
  const out: SideChatRef[] = []
  for (const { side } of tabs) {
    if (side && !out.some((r) => r.id === side.id)) out.push({ id: side.id, from: side.from, prompt: side.prompt, title: side.title ?? null, archived: false })
  }
  for (const r of listed) if (!out.some((o) => o.id === r.id)) out.push(r)
  return out
}

/**
 * The project's sessions and the main session's side chats as one list, each
 * short id unique over both. A side chat already among the sessions was kept
 * as one and stays a session. `offered`: the side chats the `@` popup lists
 * (open, with a prompt), titled as their tabs. `fileLabels`: as lib/sideChatPromptTitle reads a title.
 */
export function withSideChats(
  sessions: readonly SessionMention[],
  sides: readonly SideChatRef[],
  mainRunId: string,
  fileLabels: readonly string[],
): { list: SessionMention[]; offered: SessionMention[] } {
  const own = sides.filter((s) => s.id !== mainRunId && !sessions.some((m) => m.id === s.id))
  if (!own.length) return { list: [...sessions], offered: [] }
  const shorts = shortIds([...sessions.map((m) => m.id), ...own.map((s) => s.id)])
  const list: SessionMention[] = sessions.map((m, i) => ({ ...m, short: shorts[i] }))
  const offered: SessionMention[] = []
  own.forEach((s, i) => {
    const m: SessionMention = {
      id: s.id, short: shorts[sessions.length + i], title: sideChatDisplayTitle(s.title, s.prompt, fileLabels), archived: s.archived, sideOf: mainRunId,
    }
    list.push(m)
    if (!s.archived && s.prompt != null) offered.push(m)
  })
  return { list, offered }
}

/** "Add to session" is on once the side chat has a prompt of its own ('' = an image-only prompt counts). */
export function canReferenceSideChat(side: { prompt: string | null } | null | undefined): boolean {
  return side?.prompt != null
}

/** How many side chats the message references: its chips and the side chats of `list` its text names. */
export function sideChatRefCount(text: string, list: readonly SessionMention[], sideChats: readonly string[] = []): number {
  return new Set([...sideChats, ...findSessionRefs(text, list).filter((m) => m.sideOf).map((m) => m.id)]).size
}

/**
 * A chip or a `@session:` token `list` does not resolve (yet: a side chat list
 * still loading).
 */
export function hasUnresolvedRef(text: string, list: readonly SessionMention[], sideChats: readonly string[] = []): boolean {
  if (sideChats.some((id) => !list.some((m) => m.id === id))) return true
  if (!text.includes('@session:')) return false
  return text.split(/\s+/).some((word) => {
    const token = word.replace(TRAILING_PUNCT, '')
    return token.startsWith('@session:') && !sessionOf(token.slice(1), list)
  })
}

const TOKEN_RE = /(?<=^|\s)\S+/g
const isBlank = (c: string | undefined) => c === ' ' || c === '\t'

/**
 * `text` without its tokens naming a side chat of `list`, and those side chats'
 * ids (text order, each once). A removed token takes one space with it (the
 * one after, else the one before); its trailing punctuation, sessions, tokens
 * `list` does not resolve and line breaks stay as typed.
 */
export function liftSideChatTokens(text: string, list: readonly SessionMention[]): { text: string; ids: string[] } {
  if (!text.includes('@session:')) return { text, ids: [] }
  const ids: string[] = []
  let out = ''
  let kept = 0 // text before this index is in `out` or removed
  for (const m of text.matchAll(TOKEN_RE)) {
    const token = m[0].replace(TRAILING_PUNCT, '')
    if (!token.startsWith('@session:')) continue
    const side = sessionOf(token.slice(1), list)
    if (!side?.sideOf) continue
    if (!ids.includes(side.id)) ids.push(side.id)
    let start = m.index
    let end = start + token.length
    if (isBlank(text[end])) end++
    else if (start > kept && isBlank(text[start - 1])) start--
    out += text.slice(kept, start)
    kept = end
  }
  return { text: out + text.slice(kept), ids }
}

/**
 * What each chip shows: its side chat's title and whether it is closed. An id
 * the list lacks is untitled while the list loads, then closed (trashed, or
 * kept as a session since: no longer a side chat of this session).
 */
export function sideChatChips(
  ids: readonly string[],
  list: readonly SessionMention[],
  loaded: boolean,
): { id: string; title: string | null; archived: boolean }[] {
  return ids.map((id) => {
    const m = list.find((s) => s.id === id)
    if (m?.sideOf) return { id, title: m.title, archived: m.archived }
    return loaded ? { id, title: m?.title ?? null, archived: true } : { id, title: null, archived: false }
  })
}

/**
 * The side chat list of the session on screen, read again on every change.
 * The newest read wins: a late answer for an older one is dropped.
 */
export function createSideChatRefLoader(
  read: (mainRunId: string) => Promise<SideChatRef[]>,
  put: (mainRunId: string, refs: SideChatRef[]) => void,
  warn: (e: unknown) => void,
) {
  let latest: Promise<void> | null = null

  function refresh(mainRunId: string): Promise<void> {
    const done: Promise<void> = read(mainRunId).then(
      (refs) => {
        if (latest === done) put(mainRunId, refs)
      },
      warn,
    )
    latest = done
    return done
  }

  return { refresh }
}

/**
 * The session reference blocks of a message sent to `runId`. While the
 * composer still shows `runId` and resolves every token and chip: from its
 * list at once. Else (another session on screen since the send began, a side
 * chat list not loaded yet or failed): from `load(runId)`, a fresh list for that run.
 */
export async function sessionBlocksFor(
  runId: string,
  text: string,
  shown: { runId: string | null; list: readonly SessionMention[] },
  load: (runId: string) => Promise<SessionMention[]>,
  sideChats: readonly string[] = [],
): Promise<string[]> {
  if (shown.runId === runId && !hasUnresolvedRef(text, shown.list, sideChats)) {
    return sessionReferenceBlocks(text, shown.list, sideChats)
  }
  return sessionReferenceBlocks(text, await load(runId), sideChats)
}
