// The side chat beside the session on screen (TU-09): hidden forks of it in a
// right-side panel, one per tab (SE-08), to ask something without adding to the
// session itself.
//
// RunView creates it once (provideSideChat) and the header button and the panel
// inject it (useSideChat). The panel's state lives in stores/sideChats per main
// session, so coming back to a session shows its panel as it was; each side
// chat itself is a run the backend keeps (`runs::side_chat`). X only hides the
// panel (a tab that never ran a turn is archived then); a tab's trash archives it.
import { computed, inject, onBeforeUnmount, provide, shallowRef, watch, type InjectionKey } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { selectionAskSide, type SelectionAskSide } from '@/composables/useSelectionSurface'
import { registerMenuAction } from '@/lib/appMenu'
import { effortLevelsFor } from '@/lib/engineOptions'
import type { DraftQuote } from '@/lib/quote'
import { appendDraftQuote } from '@/lib/quoteAppend'
import type { AskSideResult } from '@/lib/selectionSurface'
import {
  sideChatDraftIds, sideChatDraftMove, sideChatHeldAfter, sideChatOrphanDraftKeys, sideChatTabDraftKey, type SideChatOutgoing,
} from '@/lib/sideChatComposer'
import { readLogFrom, SIDE_CHAT_PAGE_LIMIT } from '@/lib/sideChatHistory'
import { openKeptSession } from '@/lib/sideChatKeep'
import { clearSideOfPrompts, sideChatRevealStep } from '@/lib/sideChatNotify'
import { sideChatKeptPrompt } from '@/lib/sideChatPromptTitle'
import { canReferenceSideChat } from '@/lib/sideChatRefs'
import {
  SIDE_CHAT_ACTION, addSideChatTab, canSideChat, newSideChatTab, removeSideChatTab, selectSideChatTab, sideChatActiveTab,
  sideChatAskBlock, sideChatAskStep, sideChatCanAddTab, sideChatCanKeep, sideChatCanRelist, sideChatCanSend, sideChatContextLost,
  sideChatEntries,
  sideChatErrorKey, sideChatOpenFailure, sideChatOpenStep, sideChatOwnQuote, sideChatQuote, sideChatRestore, sideChatResumeArgs, sideChatSeed,
  sideChatStep, sideChatMissingTabs, sideChatTabBack, sideChatTabsOnHide, sideChatVisibleEntries,
  type SideChat, type SideChatPicks, type SideChatTab,
} from '@/lib/sideChat'
import { sideSend, sideWithoutEcho } from '@/lib/sideChatSend'
import { sideBgCount, sideTurn, sideTurnBusy, sideTurnSettled, type SideTurn } from '@/lib/sideChatTurn'
import type { StreamEntry } from '@/lib/streamEvents'
import { EVT_TRASH_CHANGED } from '@/lib/trash'
import { backendErrorText } from '@/lib/backendError'
import { useChatDraftsStore } from '@/stores/chatDrafts'
import { useSideChatsStore, type SideChatState } from '@/stores/sideChats'
import type { RunSession } from './useRunSession'
import { useSideChatQuoteJump } from './useSideChatQuoteJump'
import { useSideChatWindow } from './useSideChatWindow'
import { logIgnored } from '@/lib/globalErrors'

// How long X (or the trash) waits for a stopped turn to end.
const STOP_WAIT_MS = 5000
// A Rewind holds the log for a few ms: the one retry of an open it refused waits this long.
const OPEN_RETRY_MS = 300
// The backend flushes the run log every 500 ms (runs/sidecar.rs), so a read right
// at the snapshot's turn end could miss the turn's last rows.
const SIDE_LOG_SETTLE_MS = 1000

const SIDE_CHAT: InjectionKey<SideChatApi> = Symbol('sideChat')

export function provideSideChat(session: RunSession) {
  const { t, toast, live, runsStore, currentRunId, currentRun, currentStatus, isSessionWindow } = session
  const { selection, effortValue, stylePick, permissionMode, modelCatalog, sessionDefaults, selectionQuote, selectionSurface } = session
  const { accountDefaults } = session
  const store = useSideChatsStore()
  const drafts = useChatDraftsStore()
  // Its own window (SE-41) holds the panel there; the main window routes to it meanwhile.
  const win = useSideChatWindow(session)
  const panelHere = !isSessionWindow || win.inWindow

  const state = computed(() => (currentRunId.value ? store.byMain.get(currentRunId.value) ?? null : null))
  const tabs = computed(() => state.value?.tabs ?? [])
  // The tab the panel shows.
  const tab = computed(() => (state.value ? sideChatActiveTab(state.value.tabs, state.value.activeKey) : null))
  const side = computed(() => tab.value?.side ?? null)
  const shown = computed(() => !!state.value?.visible || win.isAway(currentRunId.value))
  const canAddTab = computed(() => sideChatCanAddTab(tabs.value))
  // The main window and the side chat window only: a session pop-out has no side chat.
  const available = computed(() => panelHere && !!currentRun.value && canSideChat(currentRun.value))
  const mainRunning = computed(() => currentStatus.value === 'running')

  function tabRunning(at: SideChatTab): boolean {
    return !!at.side && (live.sessions.get(at.side.id)?.status ?? at.side.status) === 'running'
  }
  const sideRunning = computed(() => !!tab.value && tabRunning(tab.value))
  // A live side run may only wait on background tasks its turn left (SE-55): the
  // tab, the composer and the log read this; hide and trash keep `tabRunning`.
  function tabTurn(at: SideChatTab): SideTurn {
    if (!at.side) return 'idle'
    const s = live.sessions.get(at.side.id)
    return sideTurn(s?.status ?? at.side.status, s?.background)
  }
  const sideTurnNow = computed<SideTurn>(() => (tab.value ? tabTurn(tab.value) : 'idle'))
  const sideBgTasks = computed(() => {
    const s = side.value ? live.sessions.get(side.value.id) : undefined
    return sideBgCount(s?.status ?? side.value?.status, s?.background)
  })

  // The active tab's turns from its log, then what streamed since that read.
  const history = shallowRef<StreamEntry[]>([])
  let liveMark = 0
  // The read started last: a quote jump waits for it before looking for the answer.
  let historyRead: Promise<void> = Promise.resolve()
  const allEntries = computed<StreamEntry[]>(() => {
    const s = side.value
    if (!s) return []
    const streamed = live.sessions.get(s.id)?.entries ?? []
    // A live copy rebuilt or released since the read holds only what came after it.
    const tail = streamed.length >= liveMark ? streamed.slice(liveMark) : streamed
    return tail.length ? [...history.value, ...tail] : history.value
  })
  // What the panel shows: without the app's internal rows; the main log keeps them.
  const entries = computed(() => sideChatVisibleEntries(allEntries.value))
  const contextLost = computed(() => (side.value ? sideChatContextLost(side.value.conversation, allEntries.value) : false))
  // A reference needs a prompt of its own: before one it names nothing the agent could read.
  const canAddToSession = computed(() => canReferenceSideChat(side.value))

  async function loadHistory(s: SideChat, current = () => true) {
    const records = await readLogFrom((after) => runsStore.getRunLogForward(s.id, after, SIDE_CHAT_PAGE_LIMIT), s.from)
    if (side.value?.id !== s.id || !current()) return
    liveMark = live.sessions.get(s.id)?.entries.length ?? 0
    history.value = sideChatEntries(records)
  }

  // What the main composer shows now, unsent picks and its permission mode included: a new side chat starts on it.
  // The fork runs on the run's engine, so a pick on the other engine is not carried.
  // A model the project turned off is not: its default (or first model on) is seeded instead.
  function picksNow(): SideChatPicks {
    const run = currentRun.value
    const choice = selection.value && selection.value.engine === run?.engine ? selection.value : null
    const kind = run?.engine === 'codex' ? 'codex' : 'claude'
    const enabled = run ? modelCatalog.enabledFor(run.project_id) : null
    const fallback = (account: string) =>
      modelCatalog.defaultModel(kind, run?.project_id, account || accountDefaults.value[kind])
    return sideChatSeed({
      engine: run?.engine ?? '',
      model: choice?.model ?? '',
      runModel: run?.model,
      effort: effortValue.value,
      claudeAccountId: run?.claude_account_id,
      codexAccountId: run?.codex_account_id,
      stylePick: stylePick.value,
      modePick: permissionMode.value,
      defaultMode: sessionDefaults.value.permissionMode,
    }, enabled, fallback)
  }

  function showError(e: unknown) {
    const key = sideChatErrorKey(e)
    toast.error(t(key ?? 'errors.session.sideChatFailed'), undefined, undefined, key ? undefined : backendErrorText(e, t))
  }

  // One read of the backend's open side chats per main session, however many ask meanwhile.
  const loading = new Map<string, Promise<SideChatState | null>>()

  /**
   * The panel of `mainRunId`: as known here, else its open side chats as tabs,
   * hidden (a restart never shows a panel by itself). Null when they could not
   * be read.
   */
  function loaded(mainRunId: string): Promise<SideChatState | null> {
    const known = store.byMain.get(mainRunId)
    if (known) return Promise.resolve(known)
    let pending = loading.get(mainRunId)
    if (!pending) {
      const picks = picksNow()
      pending = store.list(mainRunId).then((sides) => {
        // A side turn still running after a webview reload: nothing re-attaches a
        // hidden run, so listen here or its end is never heard (and the dock and
        // the tray now know it as a side chat).
        for (const s of sides) if (s.status === 'running' && !live.isListening(s.id)) live.activate(s.id, s.project_id).catch((err) => logIgnored('sideChat.followRun', err))
        return store.byMain.get(mainRunId) ?? store.restore(mainRunId, sides, picks)
      }, (e) => {
        console.warn('side chat: listing the open side chats failed', mainRunId, e)
        return null
      }).finally(() => loading.delete(mainRunId))
      loading.set(mainRunId, pending)
    }
    return pending
  }

  /**
   * `loaded` for a user's request: a list that failed says so, and nothing is
   * kept for `mainRunId` (an empty panel would hide its open side chats until a
   * restart): the next request lists again.
   */
  async function loadedOrToast(mainRunId: string): Promise<SideChatState | null> {
    const st = await loaded(mainRunId)
    if (!st) toast.error(t('run.sideChat.errors.list'))
    return st
  }

  /** `st` with a tab for each open side chat of `mainRunId` it lacks (moved here by a session merge); false when the list failed. */
  async function relist(mainRunId: string, st: SideChatState): Promise<boolean> {
    const picks = picksNow()
    try {
      // Tabs read after the list: an overlapping relist may have added the same side chat meanwhile.
      const sides = await store.list(mainRunId)
      const added = sideChatMissingTabs(st.tabs, sides, picks)
      if (!added.length) return true
      st.tabs = [...st.tabs, ...added]
      st.activeKey ??= added[added.length - 1].key
      return true
    } catch (e) {
      // The tabs known here stay; the next show lists again.
      console.warn('side chat: listing the open side chats again failed', mainRunId, e)
      return false
    }
  }

  // Main sessions whose parked notification click is being worked on: one list at a time.
  const revealing = new Set<string>()

  /**
   * A notification click the store could not apply at once (`store.reveal`):
   * list the tabs (first load, or again after a session merge), then select its
   * tab. A list that failed keeps the click for the next try.
   */
  async function settleReveal(mainRunId: string) {
    if (revealing.has(mainRunId)) return
    revealing.add(mainRunId)
    try {
      let listed = false
      for (;;) {
        const sideRunId = store.reveals.get(mainRunId)
        if (!sideRunId || currentRunId.value !== mainRunId) return
        const st = store.byMain.get(mainRunId)
        const step = sideChatRevealStep({
          loaded: !!st, hasTab: !!st?.tabs.some((x) => x.side?.id === sideRunId), listed,
          canRelist: !!st && sideChatCanRelist(st.tabs),
        })
        if (step === 'select') {
          store.reveal(mainRunId, sideRunId)
          return
        }
        if (step === 'drop') {
          store.dropReveal(mainRunId)
          return
        }
        // A fork is being made: the watch below comes back once it is.
        if (step === 'wait') return
        if (step === 'load' ? !(await loaded(mainRunId)) : !(await relist(mainRunId, st!))) return
        listed = true
      }
    } finally {
      revealing.delete(mainRunId)
    }
  }

  async function tryOpen(mainRunId: string, key: string, retried = false): Promise<void> {
    const run = currentRun.value
    const at = store.findTab(mainRunId, key)
    if (!at || !run || run.id !== mainRunId) return
    if (sideChatStep({ engine: run.engine, mainRunning: mainRunning.value, side: null, held: false }) === 'wait') {
      at.phase = 'wait'
      return
    }
    at.phase = 'opening'
    at.error = null
    try {
      const s = await store.create(mainRunId)
      const now = store.findTab(mainRunId, key)
      if (!now) {
        // Its tab was hidden or trashed meanwhile: nobody would see this fork again.
        await store.close(s.id).catch((e) => console.warn('side chat: archiving a fork without a tab failed', s.id, e))
        return
      }
      // Its draft, typed while the fork was made, follows it under the side chat's id (kept across a restart).
      const move = sideChatDraftMove(now.key, s.id)
      if (move) {
        drafts.set(move.to, drafts.get(move.from))
        drafts.clear(move.from)
        drafts.flush() // `clear` wrote `from` away at once: write `to` now too, so storage never has neither
      }
      now.side = s
      now.phase = 'open'
      // A message held for the main turn, which ended while this fork was made
      // (or while another session was on screen): it goes out now. Not while
      // another session is on screen: the send reads its state; coming back sends it.
      if (now.held !== null && currentRunId.value === mainRunId) await sendHeld(mainRunId)
    } catch (e) {
      const now = store.findTab(mainRunId, key)
      if (!now) return
      const next = sideChatOpenFailure(e, mainRunning.value, retried)
      // Nothing finished to copy yet: the main turn's end opens it.
      if (next === 'wait') {
        now.phase = 'wait'
        return
      }
      if (next === 'retry') {
        await new Promise((r) => setTimeout(r, OPEN_RETRY_MS))
        if (store.findTab(mainRunId, key) === now) await tryOpen(mainRunId, key, true)
        return
      }
      now.phase = 'error'
      const msg = sideChatErrorKey(e)
      now.error = msg ? t(msg) : backendErrorText(e, t)
    }
  }

  /** A new tab of `mainRunId`, last and selected, its fork made now (`opened` settles once it is). */
  function startTab(mainRunId: string, picks = picksNow()): { tab: SideChatTab; opened: Promise<void> } {
    const st = store.ensure(mainRunId)
    const added = addSideChatTab(st.tabs, newSideChatTab(crypto.randomUUID(), picks))
    st.tabs = added.tabs
    st.activeKey = added.activeKey
    st.visible = true
    st.focusSeq++
    return { tab: store.findTab(mainRunId, added.activeKey)!, opened: tryOpen(mainRunId, added.activeKey) }
  }

  /**
   * A new tab beside the session on screen, selected, the panel shown; its fork
   * is still being made. For callers outside the panel (`ask`, a selection's
   * "ask in side chat"): no "+" guard, every ask is a tab of its own. No tab:
   * why (AskSideResult), so a caller toasts only what was not said yet.
   */
  async function newTab(picks?: SideChatPicks): Promise<SideChatTab | Exclude<AskSideResult, 'made'>> {
    const id = currentRunId.value
    if (!id || !available.value) return 'failed'
    if (!(await loadedOrToast(id))) return 'reported'
    if (currentRunId.value !== id) return 'skipped'
    return startTab(id, picks).tab
  }

  /**
   * "Ask on the side" (SE-14): a new tab whose composer starts with `q` as a
   * quote card, the question left for the user to type. Never sends.
   */
  async function openDraft(q: DraftQuote, picks?: SideChatPicks): Promise<AskSideResult> {
    const made = await newTab(picks)
    if (typeof made === 'string') return made
    // The key its composer reads: the tab's own while the fork is made (the draft moves with it), else the side chat's.
    appendDraftQuote(sideChatTabDraftKey(made), q)
    return 'made'
  }

  /** "+": a new tab, unless a fork is being made (a fast second click makes none). */
  function addTab() {
    const id = currentRunId.value
    if (!id || !state.value || !available.value || !canAddTab.value) return
    startTab(id)
  }

  function selectTab(key: string) {
    const st = state.value
    if (!st) return
    st.activeKey = selectSideChatTab(st.tabs, key, st.activeKey)
    st.focusSeq++
  }

  /** The button toggles the panel; the menu (and /btw) opens, shows or focuses it, retrying an open that failed. */
  async function openPanel(from: 'button' | 'menu') {
    const id = currentRunId.value
    if (!id || !available.value) return
    if (win.isAway(id)) return win.forward(id, null)
    const known = store.byMain.has(id)
    const st = await loadedOrToast(id)
    if (!st || currentRunId.value !== id) return
    // A hidden panel listed earlier in this app run: a session merge may have moved side chats here since.
    // Not while a fork is being made: its side chat is listed before its tab knows it.
    if (known && !st.visible && sideChatCanRelist(st.tabs)) await relist(id, st)
    if (currentRunId.value !== id) return
    const at = sideChatActiveTab(st.tabs, st.activeKey)
    const step = sideChatOpenStep(at ? { visible: st.visible, side: at.side, phase: at.phase } : undefined, from)
    if (step === 'hide') return hide()
    // No tab (first open, or all of them archived): a first one.
    if (step === 'begin') return startTab(id).opened
    if (step === 'retry' && at) return tryOpen(id, at.key)
    st.visible = true
    st.focusSeq++
  }

  /** The header button: open or show the panel, or hide it when it is shown. */
  function toggle() {
    return openPanel('button')
  }

  /** The menu action (and an empty /btw): open, show or focus the panel; never hides it. */
  function show() {
    return openPanel('menu')
  }

  /** True once the message went out. */
  async function deliver(tab: SideChatTab, msg: SideChatOutgoing): Promise<boolean> {
    const s = tab.side
    if (!s) return false
    const text = msg.prompt
    tab.sending = true
    const before = live.sessions.get(s.id)?.status ?? s.status
    // Its first prompt names the tab at once: the prompt as sent (the typed text is
    // '' when only a quote goes), kept as side_chat_list returns it after a restart.
    const named = s.prompt === null
    if (named) s.prompt = sideChatKeptPrompt(msg.prompt)
    try {
      await live.startListening(s.id, s.project_id)
      const sent = live.pushUser(s.id, s.project_id, text, msg.images)
      await sideSend(before, {
        status: () => live.sessions.get(s.id)?.status ?? s.status,
        setStatus: (st) => live.setStatus(s.id, st),
        onDone: (cb) => live.onDone(s.id, cb),
        async resume() {
          // Again after a run end, which stops the listening.
          await live.startListening(s.id, s.project_id)
          const levels = effortLevelsFor(s.engine, tab.model, { codex: modelCatalog.codexModels })
          const a = sideChatResumeArgs(tab, levels, sessionDefaults.value.effort, text)
          await runsStore.resumeRun(s.id, a.permissionMode, a.model, false, a.effort, a.style)
        },
        send: () => runsStore.sendUserMessage(s.id, text, msg.images, undefined, msg.quotes),
        noteTurnSent: () => live.noteTurnSent(s.id),
        dropEcho() {
          const here = side.value?.id === s.id
          const drop = sideWithoutEcho(live.sessions.get(s.id)?.entries ?? [], sent, here ? liveMark : 0)
          if (drop && here) liveMark = drop.mark
          if (drop) live.replaceEntries(s.id, drop.entries)
        },
      })
      return true
    } catch (e) {
      if (named) s.prompt = null
      showError(e)
      return false
    } finally {
      tab.sending = false
    }
  }

  /** True when the message went out or waits for the main turn (held); false: the composer keeps the draft. */
  async function sendTo(tab: SideChatTab, msg: SideChatOutgoing): Promise<boolean> {
    const s = tab.side
    const run = currentRun.value
    const can = sideChatCanSend({
      hasSide: true, text: msg.prompt, attachments: msg.images.length, sending: tab.sending, sideRunning: sideTurnBusy(tabTurn(tab)),
      held: tab.held !== null,
    })
    if (!s || !run || !can) return false
    if (sideChatStep({ engine: run.engine, mainRunning: mainRunning.value, side: s, held: true }) === 'wait') {
      tab.held = msg
      return true
    }
    return deliver(tab, msg)
  }

  /** The composer's send: to the active tab. */
  function send(msg: SideChatOutgoing): Promise<boolean> {
    return tab.value ? sendTo(tab.value, msg) : Promise.resolve(false)
  }

  /**
   * `/btw` from the composer: a new tab for `question`, sent there (held for the
   * main turn on Codex). Empty: the panel as it is, or a first tab. True when it
   * was sent, held, or there was nothing to send; false when it was not (the
   * tab or a toast says why).
   */
  async function ask(question: string, picks?: SideChatPicks): Promise<boolean> {
    const id = currentRunId.value
    if (!id || !available.value) {
      toast.error(t(sideChatAskBlock(currentRun.value, isSessionWindow && !win.inWindow) ?? 'run.sideChat.errors.not_started'))
      return false
    }
    const text = question.trim()
    if (win.isAway(id)) return win.forward(id, text ? { kind: 'ask', text, picks: picksNow() } : null).then(() => true)
    if (!text) {
      await show()
      return true
    }
    if (!(await loadedOrToast(id)) || currentRunId.value !== id) return false
    const { tab: made, opened } = startTab(id, picks)
    await opened
    const now = store.findTab(id, made.key)
    if (!now || currentRunId.value !== id) return false
    const step = sideChatAskStep({
      phase: now.phase, hasSide: !!now.side, held: now.held !== null, sending: now.sending, sideRunning: tabRunning(now),
    })
    const msg = { prompt: text, images: [] }
    if (step === 'send') return sendTo(now, msg)
    if (step === 'hold') {
      // The main turn's end opens the side chat, then sends it (the mainRunning watch below).
      now.held = msg
      return true
    }
    if (step === 'busy') toast.info(t('run.sideChat.busy'))
    return false
  }

  /** The held messages of `mainRunId`'s tabs, now that its main turn ended. */
  async function sendHeld(mainRunId: string) {
    const st = store.byMain.get(mainRunId)
    const run = currentRun.value
    if (!st || !run) return
    for (const at of [...st.tabs]) {
      const s = at.side
      if (!s || at.held === null) continue
      if (sideChatStep({ engine: run.engine, mainRunning: mainRunning.value, side: s, held: true }) !== 'send-held') continue
      const msg = at.held
      at.held = null
      // Not sent: it goes back to the "waiting" line, images and all, rather than being lost.
      at.held = sideChatHeldAfter(msg, await deliver(at, msg), at.held)
    }
  }

  async function stop() {
    const s = side.value
    if (s) await runsStore.cancelRun(s.id).catch(showError)
  }

  async function untilStopped(sideRunId: string) {
    const end = Date.now() + STOP_WAIT_MS
    while (live.sessions.get(sideRunId)?.status === 'running' && Date.now() < end) {
      await new Promise((r) => setTimeout(r, 100))
    }
  }

  async function stopTurn(s: SideChat) {
    await runsStore.cancelRun(s.id)
    await untilStopped(s.id)
  }

  /**
   * X: running side turns stop first (in every tab), then the panel hides. The
   * tabs with a turn stay, with their held message and mode, so showing it
   * again is instant; a tab that never ran one is archived.
   */
  async function hide() {
    const st = state.value
    if (!st) return
    try {
      for (const at of st.tabs.filter(tabRunning)) await stopTurn(at.side!)
    } catch (e) {
      showError(e)
      return
    }
    const order = st.tabs
    const next = sideChatTabsOnHide(st.tabs, st.activeKey, tabRunning, hasDraft)
    st.tabs = next.tabs
    st.activeKey = next.activeKey
    st.visible = false
    // A tab gone without a side chat (still opening, waiting or failed) takes its draft along.
    for (const gone of order) if (!gone.side && !next.tabs.includes(gone)) drafts.clear(sideChatTabDraftKey(gone))
    for (const gone of next.archive) {
      const archived = await store.close(gone.side!.id).then(() => true, (e) => {
        // Still open in the backend: keep its tab rather than lose it.
        showError(e)
        st.tabs = sideChatTabBack(st.tabs, gone, order)
        if (!st.activeKey) st.activeKey = gone.key
        return false
      })
      if (archived) drafts.clear(sideChatTabDraftKey(gone))
    }
  }

  // A typed draft keeps a tab that never ran a turn when the panel hides.
  function hasDraft(at: SideChatTab): boolean {
    return sideChatTabDraftKey(at) in drafts.drafts
  }

  /** Tab `key` goes, with its draft; none left hides the panel (the next open makes a first one). */
  function dropTab(st: SideChatState, key: string) {
    const gone = st.tabs.find((x) => x.key === key)
    if (gone) drafts.clear(sideChatTabDraftKey(gone))
    const next = removeSideChatTab(st.tabs, key, st.activeKey)
    st.tabs = next.tabs
    st.activeKey = next.activeKey
    if (!next.tabs.length) st.visible = false
  }

  /**
   * The trash of tab `key` (the panel asks first when it has a side chat): its
   * turn stops, then its side chat is archived. A tab without one (still
   * opening, waiting, or failed) just goes: a fork that returns later finds no
   * tab and archives itself (`tryOpen`).
   */
  async function trash(key: string): Promise<boolean> {
    const st = state.value
    const at = st?.tabs.find((x) => x.key === key)
    if (!st || !at) return false
    const s = at.side
    if (!s) {
      dropTab(st, key)
      return true
    }
    try {
      if (tabRunning(at)) await stopTurn(s)
      await store.close(s.id)
    } catch (e) {
      showError(e)
      return false
    }
    dropTab(st, key)
    return true
  }

  /** "Open as new session": the active tab's side chat becomes a session of its own, in History, and opens. */
  async function keep() {
    const st = state.value
    const at = tab.value
    const s = at?.side
    // The session it came from, read before anything moves: the toast's Back opens it.
    const from = { projectId: session.projectId.value, runId: currentRunId.value ?? '' }
    if (!st || !at || !s) return
    if (!sideChatCanKeep(at)) {
      toast.error(t('run.sideChat.keepHeld'))
      return
    }
    try {
      await store.keep(s.id)
    } catch (e) {
      showError(e)
      return
    }
    // Its open prompts were raised as a side chat's: they now notify and count as this session.
    clearSideOfPrompts(live.sessions.get(s.id)?.permissionQueue ?? [])
    // In its own window the main window opens it: this window may close with its last tab.
    const handedOver = await win.kept(from.runId, s.id, s.project_id)
    dropTab(st, at.key)
    await runsStore.fetchRuns(s.project_id).catch((err) => logIgnored('sideChat.refreshRuns', err))
    // Opened at once, so nobody has to look for it in History.
    if (!handedOver) await openKeptSession({ projectId: s.project_id, runId: s.id }, from)
  }

  /** "Quote to main session" (was Bring back): a quote card of an answer (or a part of it) in the main session's composer. */
  function bringBack(text: string, anchor?: { entryId?: string; block?: number; start: number; end: number } | null, note?: string) {
    const id = currentRunId.value
    const s = side.value
    if (!id || !s || !text.trim()) return
    win.quoteToMain(id, sideChatQuote(crypto.randomUUID(), text, s.id, anchor, note))
  }

  /** "Quote" in the side chat's own log (SE-50): a quote card in the active tab's composer, the caret put there. */
  function quoteHere(text: string, anchor?: { entryId?: string; block?: number; start: number; end: number } | null, note?: string) {
    const st = state.value
    const at = tab.value
    const s = side.value
    if (!st || !at || !s || !text.trim()) return
    appendDraftQuote(sideChatTabDraftKey(at), sideChatOwnQuote(crypto.randomUUID(), text, s.id, anchor, note))
    // The side chat composer registers no focus with the quote target; it follows focusSeq.
    st.focusSeq++
  }

  /** "Add to session" (SE-40): a reference to this side chat in the main composer, not sent; the agent reads it. */
  async function addToSession(): Promise<boolean> {
    const id = currentRunId.value
    const s = side.value
    if (!id || !s || !canReferenceSideChat(s)) return false
    const added = await win.referenceToMain(id, s.id)
    if (added === 'failed') return false
    if (added === 'already') {
      toast.info(t('run.sideChat.alreadyInComposer'))
      return false
    }
    toast.success(t('run.sideChat.addedToSession'))
    return true
  }

  // The panel shows the active tab's log: another tab, another session, a fork
  // that returned, or a tab gone all read it afresh. Coming back to a tab that
  // ran meanwhile shows what it streamed.
  watch(() => side.value?.id, () => {
    history.value = []
    liveMark = 0
    if (side.value) historyRead = loadHistory(side.value)
  }, { immediate: true })

  // Coming back to a session: its panel as it was, or the side chats the backend
  // still has open (after a restart); also once it came back from its window (SE-41).
  async function settle(id: string | null) {
    if (!id || !panelHere || win.waiting.value || await win.recheck(id) || currentRunId.value !== id) return
    const back = store.returned.get(id)
    const show = win.inWindow || !!back?.show
    if (back) back.show = false
    const st = store.byMain.get(id)
    if (!st) {
      const got = await loaded(id)
      if (got && show) got.visible = true
      return
    }
    if (show) st.visible = true
    // A main turn that ended while another session was on screen: what waited for it goes ahead.
    let held = false
    for (const at of [...st.tabs]) {
      const next = sideChatRestore(at, currentRun.value?.engine ?? '', mainRunning.value)
      if (next === 'open') await tryOpen(id, at.key)
      if (next === 'send-held') held = true
    }
    if (held) await sendHeld(id)
  }
  watch([currentRunId, () => store.returned.get(currentRunId.value ?? '')?.seq], ([id]) => settle(id), { immediate: true })

  // A notification click parked for the session on screen (also one parked on an
  // earlier visit whose list failed), and again once a fork being made is done.
  watch(() => {
    const id = currentRunId.value
    const st = id ? store.byMain.get(id) : undefined
    return id && panelHere && !win.waiting.value && !store.away.has(id) && store.reveals.has(id) ? ([id, store.reveals.get(id), !st || sideChatCanRelist(st.tabs)] as const) : null
  }, (now) => {
    if (now) void settleReveal(now[0])
  }, { immediate: true })

  // The main turn ended: the waiting opens go ahead, then the held messages.
  watch(mainRunning, async (running) => {
    const id = currentRunId.value
    const st = state.value
    if (running || !id || !st) return
    for (const at of st.tabs.filter((x) => x.phase === 'wait')) await tryOpen(id, at.key)
    await sendHeld(id)
  })

  // A side turn ended, or its process closed after waiting on background tasks:
  // read its log again, the live copy only holds what follows. A turn begun
  // before the settle delay is over, or while the log is read, reads it at its own end.
  watch(sideTurnNow, (now, was) => {
    const s = side.value
    if (!s || !sideTurnSettled(was, now)) return
    setTimeout(() => {
      const settled = () => sideTurnNow.value !== 'turn' && !tab.value?.sending
      if (side.value?.id === s.id && settled()) void loadHistory(s, settled)
    }, SIDE_LOG_SETTLE_MS)
  })

  /**
   * Drafts of side chats purged with their session (Trash, storage cleanup):
   * nothing else drops them from storage. A tab here now keeps its draft,
   * whatever the backend says (one still forking has no run yet).
   */
  async function sweepDrafts() {
    const keys = Object.keys(drafts.drafts)
    const ids = sideChatDraftIds(keys)
    if (!ids.length) return
    try {
      const existing = await store.existing(ids)
      const live = new Set([...store.byMain.values(), ...store.away.values()].flatMap((st) => st.tabs.flatMap((at) => [at.key, at.side?.id ?? at.key])))
      for (const key of sideChatOrphanDraftKeys(keys, existing, live)) drafts.clear(key)
    } catch (e) {
      console.warn('side chat: sweeping the drafts of purged side chats failed', e)
    }
  }

  if (!isSessionWindow) {
    onBeforeUnmount(registerMenuAction(SIDE_CHAT_ACTION, () => void show()))
    // At start, and whenever something left the Trash or was purged.
    void sweepDrafts()
    let unlistenTrash: UnlistenFn | null = null
    let unmounted = false
    listen(EVT_TRASH_CHANGED, () => void sweepDrafts()).then((un) => {
      if (unmounted) un()
      else unlistenTrash = un
    }, (e) => console.warn('side chat: listening for Trash changes failed', e))
    onBeforeUnmount(() => {
      unmounted = true
      unlistenTrash?.()
    })
    // "Ask on the side" on a selection in the session's log: quoted as the main composer's Quote would.
    const askSide: SelectionAskSide = {
      surface: selectionSurface.surface,
      available: () => available.value,
      ask: async (text, anchor, note) => {
        const id = currentRunId.value
        if (!id || !available.value) return 'failed'
        const q = await selectionQuote(id, text, anchor, note)
        // A prompt's scan can outlast a switch: the side chat on screen is another session's then.
        if (currentRunId.value !== id) return 'skipped'
        if (win.isAway(id)) return win.forward(id, { kind: 'draft', quote: q, picks: picksNow() }).then(() => 'made' as const)
        return openDraft(q)
      },
    }
    selectionAskSide.value = askSide
    onBeforeUnmount(() => {
      if (selectionAskSide.value === askSide) selectionAskSide.value = null
    })
  }
  // The composer was built before this side chat (RunView): a typed /btw reaches it through this binding.
  session.bindSideChatAsk(ask)
  onBeforeUnmount(() => session.bindSideChatAsk(null))
  win.bind({ settle, ask, openDraft })

  const quoteJump = useSideChatQuoteJump(session, { state, side, panelHere, loadedOrToast, historyRead: () => historyRead })

  const api = {
    ...quoteJump,
    state, tabs, tab, side, shown, available, canAddTab, canAddToSession, mainRunning, sideRunning, entries, contextLost, tabRunning,
    tabTurn, sideTurnNow, sideBgTasks,
    toggle, show, newTab, openDraft, addTab, selectTab, send, ask, stop, hide, trash, keep, bringBack, quoteHere, addToSession,
    inWindow: win.inWindow, canMove: win.canMove, detach: win.detach, dock: win.dock,
  }
  provide(SIDE_CHAT, api)
  return api
}

export type SideChatApi = ReturnType<typeof provideSideChat>

export function useSideChat(): SideChatApi {
  const api = inject(SIDE_CHAT)
  if (!api) throw new Error('useSideChat() outside RunView')
  return api
}

// For parts that also render without RunView around them (the log pane's runtime test host):
// no Side chat there, so no button.
export function useSideChatIfProvided(): SideChatApi | null {
  return inject(SIDE_CHAT, null)
}
