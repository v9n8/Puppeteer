// The side chat in its own window (SE-41, lib/sideChatWindow): the part of the
// side chat (useSideChat) that knows where the panel is. In the main window it
// moves the panel out and routes the entry points to the window while the panel
// is there (lib/sideChatWindowHost keeps that book). In the side chat window it
// takes the panel over from the main window, follows the main session's run,
// mirrors its tabs back, sends quotes and references to the main composer, and
// hands the panel back when the window closes.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { emit, listen } from '@tauri-apps/api/event'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { DraftQuote } from '@/lib/quote'
import { appendDraftQuote, sendDraftQuote } from '@/lib/quoteAppend'
import type { SideChatPicks } from '@/lib/sideChat'
import { WINDOW_OPEN_RUN, type WindowOpenRun } from '@/lib/sessionLinks'
import { focusSideChatWindow } from '@/lib/sessionWindow'
import { appendSideChatRef } from '@/lib/sideChatRefActions'
import {
  HANDOFF_WAIT_MS, MOVE_WAIT_MS, SIDE_CHAT_WINDOW_EVENTS as EV, parseAction, parseHandoff, parseRosterRequest, sideChatCanMove,
  sideChatRoster, windowArrival, type SideChatAwayPanel, type SideChatBundle, type SideChatWindowAction, type WindowArrivalState,
} from '@/lib/sideChatWindow'
import {
  detachSideChat, forwardSideChatAction, handBackSideChat, recheckSideChatWindow, sendSideChatRef, sideChatBundleHere, takeSideChatBundle,
} from '@/lib/sideChatWindowHost'
import { closeThisWindow, installCloseGuard } from '@/lib/windowClose'
import { registerMergeBack } from '@/lib/windowsOverlay'
import { IS_SESSION_WINDOW, IS_SIDE_CHAT_WINDOW, SESSION_WINDOW_RUN_ID } from '@/lib/windowMode'
import { useSideChatsStore } from '@/stores/sideChats'
import type { RunSession } from './useRunSession'

/** What the side chat lends the window part: the panel's own steps. */
export interface SideChatWindowApi {
  settle: (mainRunId: string) => Promise<void>
  ask: (text: string, picks?: SideChatPicks) => Promise<boolean>
  openDraft: (q: DraftQuote, picks?: SideChatPicks) => Promise<unknown>
}

export function useSideChatWindow(session: RunSession) {
  const { t, toast, currentRunId } = session
  const store = useSideChatsStore()
  const inWindow = IS_SIDE_CHAT_WINDOW
  /** The window has not taken the panel yet: the side chat waits. */
  const waiting = ref(inWindow)
  let api: SideChatWindowApi | null = null
  const canMove = computed(() => sideChatCanMove(store.byMain.get(currentRunId.value ?? '')?.tabs ?? []))

  /** The panel of `id` is in its own window (only the main window knows). */
  function isAway(id: string | null | undefined): boolean {
    return !!id && store.away.has(id)
  }

  /** Main window: is `id` away, by label (a window may have come or gone)? Elsewhere: never. */
  function recheck(id: string): Promise<boolean> {
    return IS_SESSION_WINDOW ? Promise.resolve(false) : recheckSideChatWindow(id)
  }

  /** The header button in the main window: the panel moves to its own window. */
  async function detach() {
    const id = currentRunId.value
    if (id && !inWindow) await detachSideChat(id, session.projectId.value)
  }

  /** "Back to main window": the window closes, its close guard hands the panel back. */
  async function dock() {
    if (inWindow) await closeThisWindow().catch((e) => console.warn('side chat window: close failed', e))
  }

  /** An entry point of the main window for an away panel: done there (none: just brought forward). */
  async function forward(id: string, a: SideChatWindowAction | null): Promise<void> {
    if (a) await forwardSideChatAction(id, a)
    else await focusSideChatWindow(id)
  }

  /** "Quote to main session": a quote card in the main session's composer, in whichever window writes it. */
  function quoteToMain(id: string, q: DraftQuote, focus = false) {
    if (!inWindow) return appendDraftQuote(id, q, focus)
    sendDraftQuote(id, q, focus).catch((e) => {
      console.error('side chat window: sending a quote to the main composer failed', id, e)
      toast.error(t('run.sideChat.windowUnreachable'))
    })
  }

  /** "Add to session" (SE-40) in whichever window writes the main composer; 'failed' was toasted. */
  async function referenceToMain(id: string, sideRunId: string): Promise<'added' | 'already' | 'failed'> {
    if (!inWindow) return appendSideChatRef(id, sideRunId)
    const got = await sendSideChatRef(id, sideRunId).catch((e) => {
      console.error('side chat window: sending a reference failed', id, e)
      return 'timeout' as const
    })
    if (got !== 'timeout') return got
    toast.error(t('run.sideChat.windowUnreachable'))
    return 'failed'
  }

  /**
   * "Open as new session" in the window: the main window's History and prompts follow, and it opens
   * the session (lib/sideChatKeep). False: not handed over (the main window, or the event failed).
   */
  function kept(id: string, sideRunId: string, projectId: string): Promise<boolean> {
    if (!inWindow) return Promise.resolve(false)
    return emit(EV.kept, { mainRunId: id, sideRunId, projectId }).then(() => true, (e) => {
      console.warn('side chat window: kept', e)
      return false
    })
  }

  function bind(a: SideChatWindowApi) {
    api = a
  }

  async function runAction(mainRunId: string, a: SideChatWindowAction) {
    if (a.kind === 'ask') await api?.ask(a.text, a.picks)
    else if (a.kind === 'draft') await api?.openDraft(a.quote, a.picks)
    else store.reveal(mainRunId, a.sideRunId)
  }

  // Main window: what a window closed before it took the panel never ran (a /btw, an ask on the side) is done
  // here once the session is on screen; its panel came back from the frozen state (lib/sideChatWindowHost).
  if (!IS_SESSION_WINDOW) {
    watch(() => {
      const id = currentRunId.value
      return id && store.returned.get(id)?.actions.length ? id : null
    }, async (id) => {
      const back = id ? store.returned.get(id) : undefined
      while (id && back?.actions.length && currentRunId.value === id) {
        const a = back.actions.shift()!
        await runAction(id, a).catch((e) => console.warn('side chat: an action of a closed side chat window failed', id, e))
      }
    })
  }

  if (inWindow) setupWindow()

  function setupWindow() {
    const { live, runsStore, currentRun, projectId } = session
    const mainRunId = SESSION_WINDOW_RUN_ID ?? ''
    let me = ''
    try {
      me = getCurrentWebviewWindow().label
    } catch {
      return
    }
    let arrival: WindowArrivalState = 'waiting'
    // The session left (trashed): the window closes without handing anything back.
    let discard = false
    let docking = false
    // Ids of the forwarded actions this window ran (or is running): the dock names them.
    const ran = new Set<string>()
    const focused = ref(document.hasFocus())
    const offs: (() => void)[] = []
    let unmounted = false
    const keep = (off: () => void) => (unmounted ? off() : void offs.push(off))
    const warn = (what: string) => (e: unknown) => console.warn(`side chat window: ${what}`, mainRunId, e)

    // Actions run one after the other, once the panel settled here.
    let arrive: () => void = () => {}
    const arrived = new Promise<void>((resolve) => { arrive = resolve })
    let chain: Promise<void> = Promise.resolve()
    function act(a: SideChatWindowAction) {
      chain = chain.then(() => arrived).then(() => {
        // Closing: not run here; the dock does not name it, so the main window runs it.
        if (docking) return
        if (a.id) ran.add(a.id)
        return runAction(mainRunId, a)
      }).catch(warn('an action failed'))
    }

    // The run's row is read before the tabs open (a fork, a held send and the picks need it).
    function untilRun(): Promise<void> {
      if (currentRun.value) return Promise.resolve()
      return new Promise((resolve) => {
        const timer = setTimeout(() => done(), HANDOFF_WAIT_MS)
        const stop = watch(currentRun, (run) => {
          if (run) done()
        })
        function done() {
          clearTimeout(timer)
          stop()
          resolve()
        }
      })
    }

    const roster = computed<SideChatAwayPanel>(() => sideChatRoster(store.byMain.get(mainRunId), focused.value))
    function sendRoster(reply: boolean) {
      if (arrival === 'waiting' || docking) return
      emit(EV.roster, { mainRunId, label: me, panel: roster.value, reply }).catch(warn('roster'))
    }

    // Held messages and Codex's wait follow the main turn: this window listens to the main run too.
    async function followMainRun() {
      try {
        if ((await runsStore.listLiveRuns()).includes(mainRunId) && !live.isListening(mainRunId)) {
          await live.activate(mainRunId, projectId.value)
        }
      } catch (e) {
        warn('following the main run failed')(e)
      }
    }

    let timer: ReturnType<typeof setTimeout> | null = null
    async function onArrival(got: SideChatBundle | null | 'timeout', actions: SideChatWindowAction[]) {
      const step = windowArrival(arrival, got, docking)
      if (step === 'drop') return
      for (const a of actions) act(a)
      if (step === 'ignore') {
        if (got !== 'timeout') console.warn('side chat window: a hand-off came after the tabs were listed, ignored', mainRunId)
        return
      }
      if (timer) clearTimeout(timer)
      if (step === 'apply') takeSideChatBundle(mainRunId, got as SideChatBundle)
      else console.warn('side chat window: no hand-off from the main window, listing the tabs from the backend', mainRunId, got)
      arrival = step === 'apply' ? 'applied' : 'restored'
      await untilRun()
      waiting.value = false
      await api?.settle(mainRunId)
      arrive()
      sendRoster(false)
      emit(EV.handoffAck, { mainRunId }).catch(warn('ack'))
      void followMainRun()
    }

    listen(EV.handoff, ({ payload }) => {
      const p = parseHandoff(payload, me)
      if (p?.mainRunId === mainRunId) void onArrival(p.bundle, p.actions)
    }).then((off) => {
      keep(off)
      timer = setTimeout(() => void onArrival('timeout', []), HANDOFF_WAIT_MS)
      return emit(EV.ready, { mainRunId, label: me })
    }).catch(warn('asking for the hand-off failed'))
    listen(EV.action, ({ payload }) => {
      const p = parseAction(payload, me)
      if (p?.mainRunId === mainRunId) act(p.action)
    }).then(keep, warn('listening for actions failed'))
    listen(EV.rosterRequest, ({ payload }) => {
      const p = parseRosterRequest(payload)
      if (p && (!p.mainRunId || p.mainRunId === mainRunId)) sendRoster(true)
    }).then(keep, warn('listening for roster requests failed'))
    listen<{ run_id?: string; project_id?: string; generation?: number }>('run:activated', ({ payload }) => {
      const { run_id: id, project_id: pid, generation } = payload ?? {}
      const ours = id === mainRunId || !!store.byMain.get(mainRunId)?.tabs.some((tab) => tab.side?.id === id)
      if (id && pid && ours) live.activate(id, pid, generation).catch(warn('activating a run failed'))
    }).then(keep, warn('listening for run starts failed'))
    getCurrentWindow().onFocusChanged(({ payload }) => { focused.value = payload }).then(keep, warn('focus'))

    watch(roster, () => sendRoster(false))

    // A close (Back to main window, ⌘W / Ctrl+W, the macOS red button) hands the panel back; a quit does not.
    async function handBack() {
      docking = true
      const end = Date.now() + MOVE_WAIT_MS
      while (!canMove.value && Date.now() < end) await new Promise((r) => setTimeout(r, 100))
      const st = store.byMain.get(mainRunId)
      const bundle = st ? sideChatBundleHere(st) : null
      if (!(await handBackSideChat(mainRunId, bundle, [...ran]))) {
        console.error('side chat window: the main window did not take the panel back; it lists the tabs from the backend', mainRunId)
      }
      if (bundle?.visible ?? true) {
        await emit<WindowOpenRun>(WINDOW_OPEN_RUN, { projectId: projectId.value, runId: mainRunId, preferMain: true }).catch(warn('main window'))
      }
    }
    installCloseGuard(async (_raise, purpose) => {
      // A hand-back that failed never keeps the window open: the main window lists the tabs once it is gone.
      if (purpose === 'close' && !discard) await handBack().catch(warn('handing the panel back failed'))
      return true
    }).then(keep, warn('installing the close guard failed'))
    // The windows overlay's "Move back to main window" does what the header button does.
    onBeforeUnmount(registerMergeBack(dock))

    // X hides the panel: a window without one closes, the main window keeps its tabs hidden.
    watch(() => store.byMain.get(mainRunId)?.visible, (shown, was) => {
      if (was && !shown && arrival !== 'waiting') void dock()
    })
    // The session left (moved to the Trash): nothing to hand back.
    watch(currentRunId, (id) => {
      if (arrival === 'waiting' || id === mainRunId) return
      discard = true
      void dock()
    })

    onBeforeUnmount(() => {
      unmounted = true
      if (timer) clearTimeout(timer)
      for (const off of offs.splice(0)) off()
    })
  }

  return { inWindow, waiting, canMove, isAway, recheck, detach, dock, forward, quoteToMain, referenceToMain, kept, bind }
}
