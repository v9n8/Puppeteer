import { defineStore } from 'pinia'
import { computed, reactive } from 'vue'
import { invoke } from '@/lib/tauri'
import { SIDE_CHAT_DEFAULT_MODE, sideChatIds, type SideChat, type SideChatPicks } from '@/lib/sideChat'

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
  /** A message waiting for the main turn to end (a Codex side chat not started yet). Memory only: an app restart loses it (accepted). */
  held: string | null
  error: string | null
  sending: boolean
  /** Bumped when the panel is shown again or asked for while shown: it takes the focus. */
  focusSeq: number
  /** The panel shows this state; false: hidden by X, or restored after a restart (never persisted). */
  visible: boolean
}

/**
 * Side chat panels per main session, kept while the app runs so leaving a
 * session and coming back shows its panel as it was (the backend keeps the
 * side chat itself: `side_chat_get` restores it, hidden, after a restart). X
 * only hides a panel. The dock and the tray leave these side chats out (`ids`),
 * shown or hidden.
 */
export const useSideChatsStore = defineStore('sideChats', () => {
  const byMain = reactive(new Map<string, SideChatState>())

  const ids = computed(() => sideChatIds(byMain.values()))

  function begin(mainRunId: string, side: SideChat | null, picks: SideChatPicks, visible = true): SideChatState {
    const { model, effort, account, style } = picks
    byMain.set(mainRunId, {
      side, phase: side ? 'open' : 'opening', mode: SIDE_CHAT_DEFAULT_MODE, model, effort, account, style,
      held: null, error: null, sending: false, focusSeq: 0, visible,
    })
    return byMain.get(mainRunId)!
  }

  function drop(mainRunId: string) {
    byMain.delete(mainRunId)
  }

  /** The open side chat the backend has for `mainRunId` (none after a keep or an archive). */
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
