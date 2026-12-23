// The side chat beside the session on screen (TU-09): a hidden fork of it in a
// right-side panel, to ask something without adding to the session itself.
//
// RunView creates it once (provideSideChat) and the header button and the panel
// inject it (useSideChat). The panel's state lives in stores/sideChats per main
// session, so coming back to a session shows its panel as it was; the side chat
// itself is a run the backend keeps (`runs::side_chat`), and X only hides it.
import { computed, inject, onBeforeUnmount, provide, shallowRef, watch, type InjectionKey } from 'vue'
import { registerMenuAction } from '@/lib/appMenu'
import { effortLevelsFor } from '@/lib/engineOptions'
import { appendDraftQuote } from '@/lib/quoteAppend'
import {
  SIDE_CHAT_ACTION, canSideChat, sideChatAskBlock, sideChatAskStep, sideChatCanKeep, sideChatCanSend, sideChatContextLost,
  sideChatEntries, sideChatErrorKey, sideChatHideStep, sideChatOpenFailure, sideChatOpenStep, sideChatQuote, sideChatRestore,
  sideChatResumeArgs, sideChatSeed, sideChatStep, sideChatVisibleEntries, type SideChat, type SideChatPicks,
} from '@/lib/sideChat'
import type { StreamEntry } from '@/lib/streamEvents'
import { useSideChatsStore } from '@/stores/sideChats'
import type { RunSession } from './useRunSession'

// Pages of the side chat's own log read at a time; a side chat is a few quick turns.
const MAX_PAGES = 20
// How long X waits for a stopped turn to end before it hides the panel.
const STOP_WAIT_MS = 5000
// A Rewind holds the log for a few ms: the one retry of an open it refused waits this long.
const OPEN_RETRY_MS = 300

const SIDE_CHAT: InjectionKey<SideChatApi> = Symbol('sideChat')

export function provideSideChat(session: RunSession) {
  const { t, toast, live, runsStore, currentRunId, currentRun, currentStatus, isSessionWindow } = session
  const { selection, effortValue, stylePick, modelCatalog, sessionDefaults } = session
  const store = useSideChatsStore()

  const state = computed(() => (currentRunId.value ? store.byMain.get(currentRunId.value) ?? null : null))
  const side = computed(() => state.value?.side ?? null)
  const shown = computed(() => !!state.value?.visible)
  // The main window only: a session pop-out has no side chat.
  const available = computed(() => !isSessionWindow && !!currentRun.value && canSideChat(currentRun.value))
  const mainRunning = computed(() => currentStatus.value === 'running')
  const sideStatus = computed(() => (side.value ? live.sessions.get(side.value.id)?.status ?? side.value.status : null))
  const sideRunning = computed(() => sideStatus.value === 'running')

  // The side chat's turns from its log, then what streamed since that read.
  const history = shallowRef<StreamEntry[]>([])
  let liveMark = 0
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

  async function loadHistory(s: SideChat) {
    const records: string[] = []
    let after = s.from
    for (let n = 0; n < MAX_PAGES; n++) {
      const page = await runsStore.getRunLogForward(s.id, after)
      records.push(...page.records)
      if (!page.has_more || page.cursor <= after) break
      after = page.cursor
    }
    if (side.value?.id !== s.id) return
    liveMark = live.sessions.get(s.id)?.entries.length ?? 0
    history.value = sideChatEntries(records)
  }

  // What the main composer shows now, unsent picks included: a new side chat starts on it.
  // The fork runs on the run's engine, so a pick on the other engine is not carried.
  function picksNow(): SideChatPicks {
    const run = currentRun.value
    const choice = selection.value && selection.value.engine === run?.engine ? selection.value : null
    return sideChatSeed({
      engine: run?.engine ?? '',
      model: choice?.model ?? '',
      runModel: run?.model,
      effort: effortValue.value,
      claudeAccountId: run?.claude_account_id,
      codexAccountId: run?.codex_account_id,
      stylePick: stylePick.value,
    })
  }

  function showError(e: unknown) {
    const key = sideChatErrorKey(e)
    toast.error(key ? t(key) : String(e))
  }

  async function tryOpen(mainRunId: string, retried = false): Promise<void> {
    const st = store.byMain.get(mainRunId)
    const run = currentRun.value
    if (!st || !run || run.id !== mainRunId) return
    if (sideChatStep({ engine: run.engine, mainRunning: mainRunning.value, side: null, held: false }) === 'wait') {
      st.phase = 'wait'
      return
    }
    st.phase = 'opening'
    st.error = null
    try {
      const s = await store.open(mainRunId)
      st.side = s
      st.phase = 'open'
      if (currentRunId.value === mainRunId) await loadHistory(s)
    } catch (e) {
      const next = sideChatOpenFailure(e, mainRunning.value, retried)
      // Nothing finished to copy yet: the main turn's end opens it.
      if (next === 'wait') {
        st.phase = 'wait'
        return
      }
      if (next === 'retry') {
        await new Promise((r) => setTimeout(r, OPEN_RETRY_MS))
        if (store.byMain.get(mainRunId) === st) await tryOpen(mainRunId, true)
        return
      }
      st.phase = 'error'
      const key = sideChatErrorKey(e)
      st.error = key ? t(key) : String(e)
    }
  }

  /** The header button: open or show the panel, or hide it when it is shown (one per session). */
  async function toggle() {
    const id = currentRunId.value
    if (!id || !available.value) return
    const st = store.byMain.get(id)
    const step = sideChatOpenStep(st, 'button')
    if (step === 'hide') return hide()
    if (step === 'begin') {
      store.begin(id, null, picksNow())
      await tryOpen(id)
    } else if (st) {
      st.visible = true
      st.focusSeq++
    }
  }

  /** The menu action (and /btw): open, show or focus the panel, retrying an open that failed; never hides it. */
  async function show() {
    const id = currentRunId.value
    if (!id || !available.value) return
    const st = store.byMain.get(id)
    const step = sideChatOpenStep(st, 'menu')
    if (step === 'begin') store.begin(id, null, picksNow())
    if (step === 'begin' || step === 'retry') return tryOpen(id)
    if (!st) return
    st.visible = true
    st.focusSeq++
  }

  /** True once the message went out. */
  async function deliver(s: SideChat, text: string): Promise<boolean> {
    const st = store.byMain.get(s.main_run_id)
    if (!st) return false
    st.sending = true
    const before = sideStatus.value ?? 'done'
    try {
      await live.startListening(s.id, s.project_id)
      live.pushUser(s.id, s.project_id, text)
      if (before !== 'running') {
        live.setStatus(s.id, 'running')
        const levels = effortLevelsFor(s.engine, st.model, { codex: modelCatalog.codexModels })
        const a = sideChatResumeArgs(st, levels, sessionDefaults.value.effort, text)
        await runsStore.resumeRun(s.id, a.permissionMode, a.model, false, a.effort, a.style)
      }
      await runsStore.sendUserMessage(s.id, text)
      return true
    } catch (e) {
      live.setStatus(s.id, before)
      showError(e)
      return false
    } finally {
      st.sending = false
    }
  }

  /** True when the message went out or waits for the main turn (held); false: the panel keeps the text. */
  async function send(text: string): Promise<boolean> {
    const s = side.value
    const st = state.value
    const run = currentRun.value
    if (!s || !st || !run || !sideChatCanSend({ hasSide: true, text, sending: st.sending, sideRunning: sideRunning.value })) {
      return false
    }
    if (sideChatStep({ engine: run.engine, mainRunning: mainRunning.value, side: s, held: true }) === 'wait') {
      st.held = text
      return true
    }
    return deliver(s, text)
  }


  /**
   * `/btw` from the composer: open (or focus) the panel and send `question`
   * there. True when it was sent, held for the main turn, or there was nothing
   * to send; false when it was not (the panel or a toast says why).
   */
  async function ask(question: string): Promise<boolean> {
    const id = currentRunId.value
    if (!id || !available.value) {
      toast.error(t(sideChatAskBlock(currentRun.value, isSessionWindow) ?? 'run.sideChat.errors.not_started'))
      return false
    }
    await show()
    const text = question.trim()
    const st = store.byMain.get(id)
    if (!text) return true
    if (!st || currentRunId.value !== id) return false
    const step = sideChatAskStep({
      phase: st.phase, hasSide: !!st.side, held: st.held !== null, sending: st.sending, sideRunning: sideRunning.value,
    })
    if (step === 'send') return send(text)
    if (step === 'hold') {
      // The main turn's end opens the side chat, then sends it (the mainRunning watch below).
      st.held = text
      return true
    }
    if (step === 'busy') toast.info(t('run.sideChat.busy'))
    return false
  }

  /** The held message of `mainRunId`, now that its main turn ended. */
  async function sendHeld(mainRunId: string) {
    const st = store.byMain.get(mainRunId)
    const run = currentRun.value
    const s = st?.side
    if (!st || !s || !run || st.held === null) return
    if (sideChatStep({ engine: run.engine, mainRunning: mainRunning.value, side: s, held: true }) !== 'send-held') return
    const text = st.held
    st.held = null
    // Not sent: it goes back to the "waiting" line rather than being lost.
    if (!(await deliver(s, text)) && st.held === null) st.held = text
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

  /**
   * X: a running side turn stops first, then the panel hides. The side chat, its
   * held message and its mode stay, so showing it again is instant; with no side
   * chat made yet there is nothing to keep.
   */
  async function hide() {
    const id = currentRunId.value
    const st = state.value
    if (!id || !st) return
    if (sideChatHideStep(st) === 'drop') {
      store.drop(id)
      history.value = []
      return
    }
    const s = side.value
    if (s && sideRunning.value) {
      try {
        await runsStore.cancelRun(s.id)
        await untilStopped(s.id)
      } catch (e) {
        showError(e)
        return
      }
    }
    st.visible = false
  }

  /** "Keep as session": the side chat becomes a session of its own, in History. */
  async function keep() {
    const id = currentRunId.value
    const s = side.value
    if (!id || !s) return
    if (!sideChatCanKeep(state.value)) {
      toast.error(t('run.sideChat.keepHeld'))
      return
    }
    try {
      await store.keep(s.id)
    } catch (e) {
      showError(e)
      return
    }
    store.drop(id)
    history.value = []
    await runsStore.fetchRuns(s.project_id).catch(() => {})
    toast.success(t('run.sideChat.kept'))
  }

  /** "Bring back" an answer (or a part of it): a quote card in the main session's composer. */
  function bringBack(text: string, anchor?: { entryId?: string; block?: number; start: number; end: number } | null, note?: string) {
    const id = currentRunId.value
    const s = side.value
    if (!id || !s || !text.trim()) return
    appendDraftQuote(id, sideChatQuote(crypto.randomUUID(), text, s.id, anchor, note))
  }

  // Coming back to a session: its panel as it was, or the side chat the backend
  // still has open (after a restart).
  watch(currentRunId, async (id) => {
    history.value = []
    liveMark = 0
    if (!id || isSessionWindow) return
    const known = store.byMain.get(id)
    const next = sideChatRestore(known, currentRun.value?.engine ?? '', mainRunning.value)
    // Its main turn ended while another session was on screen: what waited for it goes ahead.
    if (next === 'open') await tryOpen(id)
    if ((next === 'history' || next === 'send-held') && known?.side) await loadHistory(known.side)
    if (next === 'send-held') await sendHeld(id)
    if (next !== 'fetch') return
    const s = await store.fetchOpen(id).catch(() => null)
    if (!s || currentRunId.value !== id || store.byMain.has(id)) return
    // Hidden: a restart never shows a panel by itself; the button shows this side chat.
    store.begin(id, s, picksNow(), false)
    // A side turn still running after a webview reload: nothing re-attaches a
    // hidden run, so listen here or its end is never heard (and the dock and
    // the tray now know it as a side chat).
    if (s.status === 'running' && !live.isListening(s.id)) live.activate(s.id, s.project_id).catch(() => {})
    await loadHistory(s)
  }, { immediate: true })

  // The main turn ended: a waiting open goes ahead, then a held message.
  watch(mainRunning, async (running) => {
    const id = currentRunId.value
    const st = state.value
    if (running || !id || !st) return
    if (st.phase === 'wait') await tryOpen(id)
    await sendHeld(id)
  })

  // A side turn ended: read its log again, the live copy only holds what follows.
  watch(sideRunning, (running, was) => {
    if (!running && was && side.value) void loadHistory(side.value)
  })

  if (!isSessionWindow) onBeforeUnmount(registerMenuAction(SIDE_CHAT_ACTION, () => void show()))
  // The composer was built before this side chat (RunView): a typed /btw reaches it through this binding.
  session.bindSideChatAsk(ask)
  onBeforeUnmount(() => session.bindSideChatAsk(null))

  const api = {
    state, side, shown, available, mainRunning, sideRunning, entries, contextLost, toggle, show, send, ask, stop, hide, keep,
    bringBack,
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
