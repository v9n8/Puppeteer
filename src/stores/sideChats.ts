import { defineStore } from 'pinia'
import { computed, reactive } from 'vue'
import { invoke } from '@/lib/tauri'
import { SIDE_CHAT_DEFAULT_MODE, type SideChat, type SideChatPicks } from '@/lib/sideChat'

/**
 * One main session's side chat panel (TU-09). Its picks (`SideChatPicks`: model,
 * effort, account, style) are its own, seeded from the main composer at open.
 */
export interface SideChatState extends SideChatPicks {
  side: SideChat | null
  /** `opening`: the fork is being made; `wait`: until the main turn ends; `error`: `error` says why. */
  phase: 'opening' | 'wait' | 'open' | 'error'
  /** The side chat's permission mode: plan until the user picks another. */
  mode: string
  /** A message waiting for the main turn to end (a Codex side chat not started yet). */
  held: string | null
  error: string | null
  sending: boolean
  /** Bumped by a second "Side chat" click: the panel takes the focus. */
  focusSeq: number
}

/**
 * Side chat panels per main session, kept while the app runs so leaving a
 * session and coming back shows its panel as it was (the backend keeps the
 * side chat itself: `side_chat_get` restores it after a restart). The dock and
 * the tray leave these side chats out (`ids`).
 */
export const useSideChatsStore = defineStore('sideChats', () => {
  const byMain = reactive(new Map<string, SideChatState>())

  const ids = computed(() => new Set([...byMain.values()].flatMap((s) => (s.side ? [s.side.id] : []))))

  function begin(mainRunId: string, side: SideChat | null, picks: SideChatPicks): SideChatState {
    const { model, effort, account, style } = picks
    byMain.set(mainRunId, {
      side, phase: side ? 'open' : 'opening', mode: SIDE_CHAT_DEFAULT_MODE, model, effort, account, style,
      held: null, error: null, sending: false, focusSeq: 0,
    })
    return byMain.get(mainRunId)!
  }

  function drop(mainRunId: string) {
    byMain.delete(mainRunId)
  }

  /** The open side chat the backend has for `mainRunId` (none after a close or a keep). */
  function fetchOpen(mainRunId: string): Promise<SideChat | null> {
    return invoke<SideChat | null>('side_chat_get', { mainRunId })
  }

  /** The open side chat of `mainRunId`, made now when there is none. */
  function open(mainRunId: string): Promise<SideChat> {
    return invoke<SideChat>('side_chat_open', { mainRunId })
  }

  function close(sideRunId: string): Promise<void> {
    return invoke<void>('side_chat_close', { runId: sideRunId })
  }

  function keep(sideRunId: string): Promise<void> {
    return invoke<void>('side_chat_keep', { runId: sideRunId })
  }

  return { byMain, ids, begin, drop, fetchOpen, open, close, keep }
})
