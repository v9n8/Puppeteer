// Telegram bots (Settings › Channels › Telegram Bot, Threads › Add from a bot): the pure
// helpers. The backend polls, keeps the buffer and builds the chains; this only maps rows,
// picks actions and orders chains. The token never passes through here.
// Kept free of Vue / Tauri / `@/` imports for `node --test`.
import type { BotSourceLike } from './channelTypes.ts'
import { FIRST_LINE_MAX, firstLine, sortChains, visibleChains, type TelegramChainLike } from './telegramImport.ts'

export type ChatState = 'pending' | 'watched' | 'ignored'

/** A chat as `list_telegram_bot_chats` returns it; title and username are someone else's data. */
export interface TelegramBotChatLike {
  chatId: number
  peer: string
  title: string
  username: string | null
  isForum: boolean
  state: ChatState
  watchedAt: number | null
  left: boolean
  gapWarning: boolean
}

export function botLabel(bot: Pick<BotSourceLike, 'username'>): string {
  return `@${bot.username}`
}

/** What a bot row says about its token or last poll, as an `errorText` code and detail (`null`: nothing). */
export function botProblem(
  bot: Pick<BotSourceLike, 'tokenUnreadable' | 'lastError' | 'storeName'>,
): { code: string; detail: string | null } | null {
  const code = bot.tokenUnreadable ? STORE_ERROR : bot.lastError
  if (!code) return null
  // Only the store error names something; another code keeps itself as the fallback detail.
  return { code, detail: code === STORE_ERROR ? bot.storeName : null }
}

const STORE_ERROR = 'secret_store_unavailable'

export type ChatAction = 'watch' | 'unwatch' | 'ignore'

/** What a chat row offers: a new chat is watched or ignored; "Stop watching" ignores it. */
export function chatActions(state: ChatState): ChatAction[] {
  if (state === 'watched') return ['unwatch']
  if (state === 'ignored') return ['watch']
  return ['watch', 'ignore']
}

/** The state `set_telegram_chat_state` gets for an action. */
export function stateOf(action: ChatAction): 'watched' | 'ignored' {
  return action === 'watch' ? 'watched' : 'ignored'
}

export const RECENT_CHAINS_MAX = 50

export interface RecentChain extends TelegramChainLike {
  /** First line of the root, at most 120 characters (plain text: shown with `{{ }}` only). */
  title: string
}

/** Chains with a reply in the chosen topic (`null`: outside topics), newest first, at most 50. */
export function recentChains(chains: readonly TelegramChainLike[], topicId: number | null): RecentChain[] {
  return sortChains(visibleChains(chains, topicId))
    .slice(0, RECENT_CHAINS_MAX)
    .map((c) => ({ ...c, title: firstLine(c.rootText, FIRST_LINE_MAX) }))
}
