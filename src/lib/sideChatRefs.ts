// A side chat referenced from its main session's composer (SE-40): "Add to
// session" puts the same `@session:<id>` token a session gets, and the `@`
// popup offers the session's own side chats. The side chats join the session
// list here, so the chip, the row under the textarea and the prompt's block
// resolve them as any session; `sideOf` marks them (lib/sessionMentions).
// Relative imports only: node --test loads this file as is.
import { TRAILING_PUNCT } from './fileLinks.ts'
import { findSessionRefs, sessionOf, sessionReferenceBlocks, shortIds, type SessionMention } from './sessionMentions.ts'

/** A side chat of the main session a reference may name (the backend's `side_chat_refs`). */
export interface SideChatRef {
  id: string
  /** Byte offset of its log where its own turns start. */
  from: number
  /** The first prompt of its own turns: its title. '' = one with no text; null before any. */
  prompt: string | null
  /** Closed: the reference still reads, its tab is gone. */
  archived: boolean
}

/** Live tabs of the main session's panel first (their prompt is current), then listed rows no tab shows. */
export function sideChatRefSources(
  tabs: readonly { side: { id: string; from: number; prompt: string | null } | null }[],
  listed: readonly SideChatRef[],
): SideChatRef[] {
  const out: SideChatRef[] = []
  for (const { side } of tabs) {
    if (side && !out.some((r) => r.id === side.id)) out.push({ id: side.id, from: side.from, prompt: side.prompt, archived: false })
  }
  for (const r of listed) if (!out.some((o) => o.id === r.id)) out.push(r)
  return out
}

const oneLine = (text: string | null) => (text ?? '').replace(/\s+/g, ' ').trim() || null

/**
 * The project's sessions and the main session's side chats as one list, each
 * short id unique over both. A side chat already among the sessions was kept
 * as one and stays a session. `offered`: the side chats the `@` popup lists
 * (open, with a prompt).
 */
export function withSideChats(
  sessions: readonly SessionMention[],
  sides: readonly SideChatRef[],
  mainRunId: string,
): { list: SessionMention[]; offered: SessionMention[] } {
  const own = sides.filter((s) => s.id !== mainRunId && !sessions.some((m) => m.id === s.id))
  if (!own.length) return { list: [...sessions], offered: [] }
  const shorts = shortIds([...sessions.map((m) => m.id), ...own.map((s) => s.id)])
  const list: SessionMention[] = sessions.map((m, i) => ({ ...m, short: shorts[i] }))
  const offered: SessionMention[] = []
  own.forEach((s, i) => {
    const m: SessionMention = {
      id: s.id, short: shorts[sessions.length + i], title: oneLine(s.prompt), archived: s.archived, sideOf: mainRunId,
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

/** `text` with `token` added at its end, separated by one space, and a space after it for typing on. */
export function appendRefToken(text: string, token: string): string {
  if (!text) return `${token} `
  return /\s$/.test(text) ? `${text}${token} ` : `${text} ${token} `
}

/** The draft names run `runId` with a `@session:` token (its full id or a prefix of it). */
export function draftNamesRun(text: string, runId: string): boolean {
  return findSessionRefs(text, [{ id: runId, short: runId, title: null, archived: false }]).length > 0
}

/** How many side chats of `list` the draft references. */
export function sideChatRefCount(text: string, list: readonly SessionMention[]): number {
  return findSessionRefs(text, list).filter((m) => m.sideOf).length
}

/** The row's text under the textarea: the side chat's title, marked when it is closed. */
export function sideChatRefRowText(m: SessionMention, labels: { untitled: string; closed: string }): string {
  const title = m.title || labels.untitled
  return m.archived ? `${title} · ${labels.closed}` : title
}

/** The text has a `@session:` token `list` does not resolve (yet: a side chat list still loading). */
export function hasUnresolvedRef(text: string, list: readonly SessionMention[]): boolean {
  if (!text.includes('@session:')) return false
  return text.split(/\s+/).some((word) => {
    const token = word.replace(TRAILING_PUNCT, '')
    return token.startsWith('@session:') && !sessionOf(token.slice(1), list)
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
 * composer still shows `runId` and resolves every token: from its list at
 * once. Else (another session on screen since the send began, a side chat list
 * not loaded yet or failed): from `load(runId)`, a fresh list for that run.
 */
export async function sessionBlocksFor(
  runId: string,
  text: string,
  shown: { runId: string | null; list: readonly SessionMention[] },
  load: (runId: string) => Promise<SessionMention[]>,
): Promise<string[]> {
  if (shown.runId === runId && !hasUnresolvedRef(text, shown.list)) return sessionReferenceBlocks(text, shown.list)
  return sessionReferenceBlocks(text, await load(runId))
}
