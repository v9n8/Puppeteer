import { defineStore } from 'pinia'
import { computed, reactive } from 'vue'
import { invoke } from '@/lib/tauri'
import { sideChatIds, sideChatRestoredTabs, type SideChat, type SideChatPicks, type SideChatTab } from '@/lib/sideChat'

/**
 * One main session's side chat panel (TU-09): its tabs (SE-08), one side chat
 * each. A tab's picks (`SideChatPicks`: model, effort, account, style) and mode
 * are its own, seeded from the main composer when the tab is made.
 */
export interface SideChatState {
  tabs: SideChatTab[]
  /** The tab the panel shows; null with no tab. */
  activeKey: string | null
  /** Bumped when the panel is shown again or asked for while shown: it takes the focus. */
  focusSeq: number
  /** The panel shows this state; false: hidden by X, or restored after a restart (never persisted). */
  visible: boolean
}

/**
 * Side chat panels per main session, kept while the app runs so leaving a
 * session and coming back shows its panel as it was (the backend keeps the
 * side chats themselves: `side_chat_list` restores the tabs, hidden, after a
 * restart). X only hides a panel. The dock and the tray leave these side chats
 * out (`ids`), every tab, shown or hidden.
 */
export const useSideChatsStore = defineStore('sideChats', () => {
  const byMain = reactive(new Map<string, SideChatState>())

  const ids = computed(() => sideChatIds(byMain.values()))

  /** The panel of `mainRunId`, made hidden and empty when it has none yet. */
  function ensure(mainRunId: string): SideChatState {
    if (!byMain.has(mainRunId)) byMain.set(mainRunId, { tabs: [], activeKey: null, focusSeq: 0, visible: false })
    return byMain.get(mainRunId)!
  }

  /** The panel of `mainRunId` with the tabs of its open side chats (`list`): hidden, the newest active. */
  function restore(mainRunId: string, sides: SideChat[], picks: SideChatPicks): SideChatState {
    const st = ensure(mainRunId)
    const { tabs, activeKey } = sideChatRestoredTabs(sides, picks)
    st.tabs = tabs
    st.activeKey = activeKey
    return st
  }

  /** Tab `key` of `mainRunId`'s panel (reactive); undefined once it is gone. */
  function findTab(mainRunId: string, key: string): SideChatTab | undefined {
    return byMain.get(mainRunId)?.tabs.find((tab) => tab.key === key)
  }

  /** The open side chats of `mainRunId`, oldest first (none after a keep or an archive). */
  function list(mainRunId: string): Promise<SideChat[]> {
    return invoke<SideChat[]>('side_chat_list', { mainRunId })
  }

  /** A new side chat of `mainRunId`, whatever others are open: a new tab's. */
  function create(mainRunId: string): Promise<SideChat> {
    return invoke<SideChat>('side_chat_new', { mainRunId })
  }

  function close(sideRunId: string): Promise<void> {
    return invoke<void>('side_chat_close', { runId: sideRunId })
  }

  function keep(sideRunId: string): Promise<void> {
    return invoke<void>('side_chat_keep', { runId: sideRunId })
  }

  /** Which of `ids` are side chats that can show again (open, or trashed with their session). */
  function existing(ids: string[]): Promise<string[]> {
    return invoke<string[]>('side_chat_existing', { ids })
  }

  return { byMain, ids, ensure, restore, findTab, list, create, close, keep, existing }
})
