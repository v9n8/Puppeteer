// Telegram export import (Threads › Add › Import from Telegram, Settings ›
// Channels): the dialog's pure helpers. The backend reads the file and builds
// the chains (`telegram_export_inspect`); this only picks, orders and formats.
// Kept free of Vue / Tauri / `@/` imports for `node --test`.

/** One reply chain as `telegram_export_inspect` returns it (no message bodies). */
export interface TelegramChainLike {
  rootId: number
  topicId: number | null
  /** Plain text of the root (untrusted: shown with `{{ }}` only). */
  rootText: string
  replies: number
  rootDate: number
  lastDate: number
}

export interface TelegramTopicLike {
  id: number
  name: string
  messages: number
  date: number
}

export interface TelegramChatLike {
  peer: string
  /** `tg:<peer>`: the key Settings › Channels uses for the chat. */
  key: string
  name: string
  kind: string
  skipped: number
  topics: TelegramTopicLike[]
  chains: TelegramChainLike[]
}

export interface TelegramExportLike {
  chats: TelegramChatLike[]
  skipped: number
}

export const FIRST_LINE_MAX = 120

/** The first non-empty line, spaces collapsed, at most `max` characters. */
export function firstLine(text: string, max = FIRST_LINE_MAX): string {
  const line = (text.split('\n').find((l) => l.trim()) ?? '').replace(/\s+/g, ' ').trim()
  const chars = [...line]
  return chars.length <= max ? line : `${chars.slice(0, max - 1).join('')}…`
}

/** Chains worth listing: a root with at least one reply, in the chosen topic (`null`: outside topics). */
export function visibleChains(chains: readonly TelegramChainLike[], topicId: number | null): TelegramChainLike[] {
  return chains.filter((c) => c.replies >= 1 && (c.topicId ?? null) === topicId)
}

/** Latest activity first; ties by the newer root. */
export function sortChains(chains: readonly TelegramChainLike[]): TelegramChainLike[] {
  return [...chains].sort((a, b) => b.lastDate - a.lastDate || b.rootId - a.rootId)
}

/** The chat a Channels row (`tg:<peer>`) points at, when the file has it. */
export function chatForPeer(chats: readonly TelegramChatLike[], key: string | null | undefined): TelegramChatLike | null {
  if (!key) return null
  return chats.find((c) => c.key === key) ?? null
}

/** `tg:<peer>` of a thread's channel id (`tg:<peer>:<topic>` included); null for other sources. */
export function peerOfChannelId(channelId: string | null | undefined): string | null {
  const m = /^tg:([^:]+)/.exec(channelId ?? '')
  return m ? `tg:${m[1]}` : null
}

/** Arguments of `telegram_export_import`. */
export function importArgs(o: {
  path: string
  chat: Pick<TelegramChatLike, 'peer'>
  topicId: number | null
  roots: Iterable<number>
  wholeTopic: boolean
  projectId: string | null
}) {
  return {
    path: o.path,
    peer: o.chat.peer,
    topicId: o.topicId,
    roots: o.wholeTopic ? [] : [...o.roots],
    wholeTopic: o.wholeTopic && o.topicId !== null,
    projectId: o.projectId,
  }
}
