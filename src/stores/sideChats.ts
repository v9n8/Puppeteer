import { defineStore } from 'pinia'
import { computed, reactive } from 'vue'
import { invoke } from '@/lib/tauri'
import { sideChatIds, sideChatRestoredTabs, type SideChat, type SideChatPicks, type SideChatTab } from '@/lib/sideChat'
import { sideChatNameInput } from '@/lib/sideChatPromptTitle'
import { revealSideChatTab, sideChatPanels, sideChatPanelsWith, sideChatShowing } from '@/lib/sideChatNotify'
import type { SideChatRef } from '@/lib/sideChatRefs'
import type { SideChatAwayPanel, SideChatWindowAction } from '@/lib/sideChatWindow'

/**
 * One main session's side chat panel (TU-09): its tabs (SE-08), one side chat
 * each. A tab's picks (`SideChatPicks`: model, effort, account, style, mode,
 * and the off model it moved from) are its own, seeded from the main composer
 * when the tab is made.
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
 * restart). X only hides a panel. The dock and the tray count these side chats
 * on their main session's row (`panels`), every tab, shown or hidden. A panel
 * in its own window (SE-41) is not in `byMain` here: `away` mirrors it.
 */
export const useSideChatsStore = defineStore('sideChats', () => {
  const byMain = reactive(new Map<string, SideChatState>())
  /** Side chat id → main run id of a live side chat attached before its panel was loaded (a webview reload). */
  const detached = reactive(new Map<string, string>())

  /** main run id → its panel as its own window reports it (lib/sideChatWindowHost), read-only. */
  const away = reactive(new Map<string, SideChatAwayPanel>())
  /**
   * main run id → its panel came back from its window (`show`: list it and show it, the window gave nothing;
   * `actions`: entry points the window never ran, done here).
   */
  const returned = reactive(new Map<string, { seq: number; show: boolean; actions: SideChatWindowAction[] }>())

  const ids = computed(() => new Set([...sideChatIds(byMain.values()), ...sideChatIds(away.values()), ...detached.keys()]))
  /** [main run id, the side chat ids of its tabs], for `sideChatMainBySide`. */
  const panels = computed(() => sideChatPanelsWith([...sideChatPanels(byMain), ...sideChatPanels(away)], detached))
  /** main run id → side chat a notification click asked to show, until its tab is listed (`useSideChat`). */
  const reveals = reactive(new Map<string, string>())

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

  /** The side chats of `mainRunId` a draft may reference: open and closed, not trashed. */
  function refs(mainRunId: string): Promise<SideChatRef[]> {
    return invoke<SideChatRef[]>('side_chat_refs', { mainRunId })
  }

  /** A new side chat of `mainRunId`, whatever others are open: a new tab's. */
  function create(mainRunId: string): Promise<SideChat> {
    return invoke<SideChat>('side_chat_new', { mainRunId })
  }

  function close(sideRunId: string): Promise<void> {
    return invoke<void>('side_chat_close', { runId: sideRunId })
  }

  async function keep(sideRunId: string): Promise<void> {
    await invoke<void>('side_chat_keep', { runId: sideRunId })
    // A session now: no longer folded into its main session's row.
    detached.delete(sideRunId)
  }

  /**
   * Name side chat `sideRunId` of `mainRunId` ('' clears the name). Its tabs show
   * the name only once the backend took it, found by id: a relist meanwhile may
   * have replaced the tab objects.
   */
  async function rename(mainRunId: string, sideRunId: string, name: string): Promise<void> {
    await invoke<void>('rename_run', { runId: sideRunId, title: name })
    const title = sideChatNameInput(name)
    for (const tab of byMain.get(mainRunId)?.tabs ?? []) if (tab.side?.id === sideRunId) tab.side.title = title
  }

  /** Record side chat `sideRunId` of `mainRunId`, re-attached after a reload before its panel is loaded. */
  function noteDetached(sideRunId: string, mainRunId: string) {
    detached.set(sideRunId, mainRunId)
  }

  /** The open side chats among `runIds`, with their main session and project. */
  function byIds(runIds: string[]): Promise<SideChat[]> {
    return invoke<SideChat[]>('side_chat_by_ids', { ids: runIds })
  }

  /** Which of `ids` are side chats that can show again (open, or trashed with their session). */
  function existing(ids: string[]): Promise<string[]> {
    return invoke<string[]>('side_chat_existing', { ids })
  }

  /** The panel of `mainRunId` is shown with side chat `sideRunId` as its active tab. */
  function showing(mainRunId: string, sideRunId: string): boolean {
    return sideChatShowing(byMain.get(mainRunId), sideRunId)
  }

  /** The panel of `mainRunId` in its own focused window shows side chat `sideRunId`. */
  function showingAway(mainRunId: string, sideRunId: string): boolean {
    const st = away.get(mainRunId)
    return !!st?.focused && sideChatShowing(st, sideRunId)
  }

  /**
   * Show side chat `sideRunId` in its main session's panel, its tab selected.
   * Tabs not loaded yet, or none with it yet (a session merge moved it here):
   * parked in `reveals`, the panel lists them and selects it (`useSideChat`).
   */
  function reveal(mainRunId: string, sideRunId: string) {
    const st = byMain.get(mainRunId)
    if (st && revealSideChatTab(st, sideRunId)) reveals.delete(mainRunId)
    else reveals.set(mainRunId, sideRunId)
  }

  /** Forget the click parked for `mainRunId`: its side chat is no longer open. */
  function dropReveal(mainRunId: string) {
    reveals.delete(mainRunId)
  }

  return {
    byMain, away, returned, ids, panels, reveals, ensure, restore, findTab, list, refs, create, close, keep, rename, noteDetached, byIds, existing, showing,
    showingAway, reveal, dropReveal,
  }
})
