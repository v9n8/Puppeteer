// RunView's state, shared with the components it is split into (UX-03).
//
// RunView creates it once (createRunSession) and each part under
// components/sessions injects it (useRunSession). Per-view rather than module
// state, so every watcher and listener stops when the view unmounts. The parts
// are built in the order their watchers used to be declared in RunView, so the
// watchers still fire in the same order.
import {
  onMounted, onBeforeUnmount, onUnmounted, nextTick, provide, inject, watch, type InjectionKey,
} from 'vue'
import { registerMenuAction } from '@/lib/appMenu'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { hitFromRouteQuery } from '@/lib/sessionSearch'
import { EVT_TRASH_CHANGED } from '@/lib/trash'
import { nativeDropPoint, treeDropTargetAt } from '@/lib/fileTreeDnd'
import { useRunSessionCore, type RunSessionCore } from './useRunSessionCore'
import { useRunConductor, type RunConductor } from './useRunConductor'
import { useRunSubagents, type RunSubagents } from './useRunSubagents'
import { useRunLog, type RunLog, type RunLogLate } from './useRunLog'
import { useLiveLogFind, type LiveLogFind } from './useLiveLogFind'
import { useRunHeaderInfo, type RunHeaderInfo } from './useRunHeaderInfo'
import { useRunHistoryList, type RunHistoryList } from './useRunHistoryList'
import { useRunComposer, type RunComposer } from './useRunComposer'
import { useSessionLeaveGuard } from './useSessionLeaveGuard'
import { linkedIssueNumber } from '@/lib/fetchInput'
import { droppedViewReload } from '@/lib/liveEviction'

export type RunSession = RunSessionCore & RunConductor & RunLog & LiveLogFind & RunHeaderInfo & RunHistoryList & RunComposer
  & RunSubagents

const RUN_SESSION: InjectionKey<RunSession> = Symbol('runSession')

export function createRunSession(): RunSession {
  const core = useRunSessionCore()
  const conductor = useRunConductor(core)
  const late = {} as RunLogLate
  const log = useRunLog(core, late)
  // The run on screen keeps its transcript (lib/liveEviction): releasing it would reload the pane and lose its place.
  let leaveScreen: (() => void) | null = null
  watch(core.currentRunId, (id) => {
    leaveScreen?.()
    leaveScreen = id ? core.live.holdOnScreen(id) : null
  }, { immediate: true })
  onUnmounted(() => leaveScreen?.())
  // A released run opened from its log, revived by a new turn: back to live.
  // `sessions.get`, not `get`: watching must not touch the LRU clock.
  watch(
    () => { const id = core.currentRunId.value; return id && core.live.sessions.get(id)?.entriesDropped ? id : null },
    (droppedId, was) => {
      const id = core.currentRunId.value
      const reload = droppedViewReload(droppedId, was, id, !!(id && core.live.sessions.get(id)))
      if (reload) void log.loadRunLog(reload)
    },
  )
  const liveFind = useLiveLogFind(core, log)
  const subagents = useRunSubagents(core, conductor, log)
  const header = useRunHeaderInfo(core)
  // Switching Session drops the file tabs' unsaved edits: these entry points ask
  // first. A fork in a session pop-out stays on its one session.
  const leave = useSessionLeaveGuard()
  const guardedLog: RunLog = {
    ...log,
    loadRunLog: leave.guard(log.loadRunLog, (runId) => runId),
    openSession: leave.guard(log.openSession, (runId) => runId),
    forkRun: leave.guard(log.forkRun, () => (core.isSessionWindow ? core.currentRunId.value : null)),
  }
  const historyList = useRunHistoryList(core, conductor, guardedLog)
  // The raw loadRunLog: a new session already asked before it was created.
  const composer = useRunComposer(core, conductor, { ...log, forkRun: guardedLog.forkRun }, header)
  late.closeRunSettingsMenu = composer.closeRunSettingsMenu
  late.dismissSelection = composer.selectionSurface.dismiss
  late.carryPicks = composer.carryPicks
  // A call that will only refuse (busy, no usable fetch input) keeps the Session
  // on screen, so it does not ask. A PR with no linked issue fails its fetch and
  // asks for the number: the same fetch, so the edits discarded for it stay answered.
  const onScreen = () => core.currentRunId.value
  const fetchAnswered = new Set<string>()
  const guardedFetch = leave.guard<[override?: number]>(
    historyList.handleFetch, () => (historyList.detectedRef.value ? null : onScreen()), fetchAnswered,
  )
  const session: RunSession = {
    ...core, ...conductor, ...guardedLog, ...liveFind, ...header, ...historyList, ...composer, ...subagents,
    handleNewSession: leave.guard(composer.handleNewSession, () => null),
    startNewEngineSession: leave.guard(composer.startNewEngineSession, () => (composer.engineSwitchBusy.value ? onScreen() : null)),
    doHandoff: leave.guard(composer.doHandoff, () => (composer.engineSwitchBusy.value ? onScreen() : null)),
    handleFetch: (override?: number) => {
      fetchAnswered.clear()
      return guardedFetch(override)
    },
    handleSubmitLinkedIssue: leave.guard(
      historyList.handleSubmitLinkedIssue,
      () => (historyList.detectedRef.value && linkedIssueNumber(historyList.linkedIssueInput.value) !== null ? null : onScreen()),
      fetchAnswered,
    ),
  }
  useRunViewLifecycle(session)
  provide(RUN_SESSION, session)
  return session
}

export function useRunSession(): RunSession {
  const session = inject(RUN_SESSION)
  if (!session) throw new Error('useRunSession() called outside RunView')
  return session
}

/** For components that also render outside RunView (the log in the phone controller). */
export function useRunSessionOptional(): RunSession | null {
  return inject(RUN_SESSION, null)
}

// Mount / unmount work that spans the parts: the first load, app-wide menu and
// window listeners, file drops and the transcript watcher.

function useRunViewLifecycle(s: RunSession) {
  const {
    route, projectStore, runsStore, live, conductorStore, ghStore, glStore, awsStore, azureStore,
    claudeStore, codexStore, appSettings, modelCatalog, toast, projectId, activeRunId,
    currentRunId, loadMarkdown, scrollMemory, onTurnNavKey, onWindowPointerUp, openRouteSearchHit,
    loadRunLog, loadProjectServers, repos, onRunSettingsPointerDown, onAccountMenuPointerDown, handleNewSession,
    isDraggingFile, addDroppedPaths, composerVisible, autoResizeComposer, ensureProjectFiles,
    setupMentionBridge, clearActiveRunState, currentStatus, router,
  } = s

  onMounted(async () => {
    loadMarkdown()
    nextTick(autoResizeComposer)
    document.addEventListener('mousedown', onRunSettingsPointerDown)
    document.addEventListener('mousedown', onAccountMenuPointerDown)
    // File → New Session (⌘N) follows the same defaults as the rail.
    unbindNewSessionMenu = registerMenuAction('file.newSession', () => {
      void handleNewSession()
    })
    // Hydrate the persisted model caches so the composer's picker shows the last
    // refreshed lists (no discovery here — refresh is manual in Settings).
    modelCatalog.ensureLoaded().catch(() => {})
    // Needed for the composer's engine default.
    appSettings.ensureLoaded().catch(() => {})
    if (projectStore.projects.length === 0) {
      await projectStore.fetchProjects()
    }
    // GĐ6 (AC3): ensure account metadata is available for the header badge.
    if (ghStore.accounts.length === 0) ghStore.fetch().catch(() => {})
    if (glStore.accounts.length === 0) glStore.fetch().catch(() => {})
    // The composer waits on both lists to resolve the session's account.
    if (!claudeStore.loaded) claudeStore.fetch().catch(() => {})
    if (!codexStore.loaded) codexStore.fetch().catch(() => {})
    // Header chips: which VPS servers + AWS account this project is wired to.
    if (awsStore.accounts.length === 0) awsStore.fetch().catch(() => {})
    if (azureStore.accounts.length === 0) azureStore.fetch().catch(() => {})
    loadProjectServers()
    repos.value = await projectStore.listRepos(projectId.value)
    // Opening the view is the one point where History takes the fresh activity
    // order; later background refetches keep the rows where they are.
    await runsStore.fetchRuns(projectId.value, { keepOrder: false })
    // Preload the project file list so inline-code mentions resolve to links.
    // Not awaited: walking a big repo must not hold back the log, which re-links
    // its messages when the list lands (fileListVersion).
    ensureProjectFiles().catch(() => {})
    if (activeRunId.value) {
      const searchHit = hitFromRouteQuery(route.query)
      // Open at the hit, not where the reader last left this run.
      if (searchHit) scrollMemory.forget(activeRunId.value)
      await loadRunLog(activeRunId.value)
      if (searchHit) await openRouteSearchHit(searchHit)
    } else {
      // Bare project route (no runId): reopen the most recent session so the user
      // lands back on their last conversation instead of an empty screen. Runs are
      // sorted pinned-first then last-activity desc, so the first one is the one
      // the user worked on most recently.
      // With no runs at all, the "chưa có session nào" empty state is shown.
      const latest = runsStore.runs[0]
      if (latest) await loadRunLog(latest.id)
    }
    window.addEventListener('focus', onAppFocus)
    window.addEventListener('pointerup', onWindowPointerUp)
    window.addEventListener('keydown', onTurnNavKey)
    setupMentionBridge()

    // Drag-and-drop files into the composer. Tauri intercepts OS file drops at the
    // native layer (dragDropEnabled defaults on), so the webview's HTML5 `drop`
    // carries no paths — we must use the native event, which gives absolute paths.
    // Drops landing on the file explorer belong to it (copied into the folder
    // under the cursor), so the composer ignores those positions.
    dragDropUnlisten = await getCurrentWebview().onDragDropEvent((event) => {
      if (!composerVisible.value) return
      const p = event.payload
      const overTree = p.type !== 'leave' && (() => {
        const { x, y } = nativeDropPoint(p.position)
        return treeDropTargetAt(x, y) !== null
      })()
      if (p.type === 'enter' || p.type === 'over') {
        isDraggingFile.value = !overTree
      } else if (p.type === 'leave') {
        isDraggingFile.value = false
      } else if (p.type === 'drop') {
        isDraggingFile.value = false
        if (!overTree) void addDroppedPaths(p.paths).catch((e) => toast.error(String(e)))
      }
    })

    // Mirror in any sessions created/continued outside Puppeteer while it was closed
    // (both engines), then surface them in the sidebar.
    Promise.all([
      runsStore.reconcileClaudeSessions(projectId.value).catch(() => 0),
      runsStore.reconcileCodexSessions(projectId.value).catch(() => 0),
    ]).then(([a, b]) => { if (a + b > 0) runsStore.fetchRuns(projectId.value) })

    // Live mirror: the backend watches the shared Claude transcript store and
    // emits this when a session changes (new turns from the CLI / VS Code, or a
    // brand-new external session). Refetch the list and reload the viewed run.
    sessionsChangedUnlisten = await listen<{ project_id: string; run_id?: string }>(
      'sessions:changed',
      (event) => {
        if (event.payload?.project_id !== projectId.value) return
        // Always refresh the sidebar list. Only reload the on-screen log when the
        // run that changed is the one being viewed — other sessions in the project
        // changing shouldn't force a reload of the open conversation. Another run
        // is read from its file when next opened (lib/liveLogStale, CO-27).
        runsStore.fetchRuns(projectId.value)
        if (event.payload.run_id && event.payload.run_id === currentRunId.value) {
          refreshViewedRunOnFocus(true)
        }
      },
    )
    // Sessions moved to / out of the Trash elsewhere (another window, the Trash
    // screen): History follows.
    trashChangedUnlisten = await listen(EVT_TRASH_CHANGED, async () => {
      await runsStore.fetchRuns(projectId.value)
      // The open session may have been trashed elsewhere (e.g. "delete all" on the
      // Project overview): drop its log and composer binding like handleDeleteRun.
      const openId = currentRunId.value
      if (openId && !runsStore.runs.some(r => r.id === openId) && currentStatus.value !== 'running') {
        clearActiveRunState()
        if (activeRunId.value === openId) router.replace(`/projects/${projectId.value}`)
      }
    })
  })

  // When the window regains focus, the run on screen may have been continued
  // outside Puppeteer (claude CLI / VS Code extension write to the same session
  // transcript). Re-read its on-disk log so those external turns show up.
  // Skip live sessions — those stream their own updates in real time.
  let sessionsChangedUnlisten: UnlistenFn | null = null
  let trashChangedUnlisten: UnlistenFn | null = null
  let dragDropUnlisten: UnlistenFn | null = null

  // Unbound on unmount so the menu item stops firing into a dead screen.
  let unbindNewSessionMenu: (() => void) | null = null

  // `force` = the on-disk transcript actually changed (the sessions:changed file
  // watcher fired), so we must re-read even a run we hold live in memory. A plain
  // window refocus passes force=false: it must NOT blank + re-render the viewed
  // run (that was the visible "flash" on every refocus). loadRunLog then keeps a
  // live session on screen as-is, and for a history view re-reads but no-ops when
  // the content is byte-identical.
  async function refreshViewedRunOnFocus(force = false) {
    const id = currentRunId.value
    if (!id) return
    const ls = live.get(id)
    if (ls && ls.status === 'running') return
    await loadRunLog(id, { preferDisk: true, force })
  }

  // Wrapper for the window 'focus' event: the DOM passes an Event as the first
  // arg, which must not be read as `force` (it's truthy).
  function onAppFocus() {
    void refreshViewedRunOnFocus(false)
    // Safety-net for the event-driven conductor panel: catch any `conductor:changed`
    // event that may have been missed while the window was in the background.
    if (conductorStore.selectedId) void conductorStore.refreshDetail()
  }

  // Leaving the screen (e.g. switching project tabs remounts RunView): save the
  // reading position while the output is still in the DOM.
  onBeforeUnmount(() => scrollMemory.dispose())

  onUnmounted(() => {
    // Run event listeners live in the liveRuns store, so they intentionally
    // survive this component unmounting — that's what lets runs keep streaming
    // while the user is on another screen.
    unbindNewSessionMenu?.()
    unbindNewSessionMenu = null
    conductorStore.stopPolling()
    window.removeEventListener('focus', onAppFocus)
    document.removeEventListener('mousedown', onRunSettingsPointerDown)
    document.removeEventListener('mousedown', onAccountMenuPointerDown)
    window.removeEventListener('pointerup', onWindowPointerUp)
    window.removeEventListener('keydown', onTurnNavKey)
    sessionsChangedUnlisten?.()
    sessionsChangedUnlisten = null
    trashChangedUnlisten?.()
    trashChangedUnlisten = null
    dragDropUnlisten?.()
    dragDropUnlisten = null
  })
}
