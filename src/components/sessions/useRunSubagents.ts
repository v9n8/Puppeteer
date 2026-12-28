// The sub-agent section of the agents panel (UX-111): the run on screen's
// sub-agents (lib/subagentList), which one is open in the panel, Stop for a
// background one, and the request that scrolls the transcript to an Agent card.
// It reads the entries the log pane shows (the on-disk log when one is open,
// else the live ones), like the turn status bar (useTurnStatus); viewing a
// worker in-place, they are that worker's. Those are a window of the log, so
// the whole log's Agent calls are read too and fill in the rest
// (lib/subagentDisk, UX-113); a running row with no news for a while turns
// `stale` (lib/subagentQuiet). The panel can move to its own window (UX-119):
// while that window is open the run's screen leaves it out. Part of the RunView
// split (see useRunSession.ts).
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { agentsPanelPlace, agentsPanelVisible, dockedPanelStep } from '@/lib/agentsPanel'
import { AGENTS_WINDOW_DOCKED, agentsWindowLabel, openAgentsWindow, type AgentsWindowDocked } from '@/lib/sessionWindow'
import { IS_AGENTS_WINDOW } from '@/lib/windowMode'
import { WINDOWS_CHANGED } from '@/lib/windowsOverlay'
import { parseStreamLogWindow, type StreamEntry } from '@/lib/streamEvents'
import { subagentGroups } from '@/lib/subagentGroups'
import { isActive, subagentRows, type SubagentRow } from '@/lib/subagentList'
import { diskRowsRunning, withDiskRows } from '@/lib/subagentDisk'
import { nextSeen, withQuiet, type Seen } from '@/lib/subagentQuiet'
import { visibleInterval } from '@/lib/visibleInterval'
import { backendErrorText } from '@/lib/backendError'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunConductor } from './useRunConductor'
import type { RunLog } from './useRunLog'

const DISK_POLL_MS = 10_000

export function useRunSubagents(core: RunSessionCore, conductor: RunConductor, log: RunLog) {
  const { t, runsStore, features, toast, session, liveEntries, currentStatus, currentRunId, projectId } = core
  const { isViewingHistory, historyEntries } = log

  const entries = computed(() => (isViewingHistory.value ? historyEntries.value : liveEntries.value))
  const subagentsLive = computed(() => !isViewingHistory.value && currentStatus.value === 'running')
  // One grouping pass per entries change, as StreamLog's own.
  const groups = computed(() => subagentGroups(entries.value))
  const context = computed(() => ({
    live: subagentsLive.value,
    bgTasks: subagentsLive.value ? session.value?.background?.tasks ?? [] : [],
  }))

  // The whole log's Agent calls, read again when the run on screen or its status
  // changes, and every 10 s while a row only they have runs (UX-114).
  const diskEntries = shallowRef<StreamEntry[]>([])
  let diskRun: string | null = null
  let diskSeq = 0
  async function loadDisk(runId: string | null) {
    const seq = ++diskSeq
    if (runId !== diskRun) diskEntries.value = []
    diskRun = runId
    if (!runId) return
    try {
      const records = await runsStore.getRunSubagentRecords(runId)
      if (seq === diskSeq) diskEntries.value = parseStreamLogWindow(records).entries
    } catch (e) {
      console.warn('[useRunSubagents] sub-agent records failed', runId, e)
    }
  }
  watch([currentRunId, currentStatus], ([runId]) => loadDisk(runId), { immediate: true })
  const diskRows = computed(() => {
    const d = diskEntries.value
    return d.length ? subagentRows(d, subagentGroups(d), context.value) : []
  })
  const baseRows = computed(() => withDiskRows(subagentRows(entries.value, groups.value, context.value), diskRows.value))
  let stopDiskTimer: (() => void) | null = null
  const stopDiskPoll = () => {
    stopDiskTimer?.()
    stopDiskTimer = null
  }
  watch(() => subagentsLive.value && diskRowsRunning(baseRows.value), (on) => {
    stopDiskPoll()
    if (on) stopDiskTimer = visibleInterval(() => void loadDisk(currentRunId.value), DISK_POLL_MS)
  }, { immediate: true })
  onScopeDispose(stopDiskPoll)

  // A 1 s clock, only while a row runs: its time and how long it has been quiet.
  const subagentNow = ref(Date.now())
  let stopTimer: (() => void) | null = null
  const stopClock = () => {
    stopTimer?.()
    stopTimer = null
  }
  watch(
    () => baseRows.value.some((r) => r.state === 'running'),
    (ticking) => {
      stopClock()
      if (!ticking) return
      subagentNow.value = Date.now()
      stopTimer = visibleInterval(() => { subagentNow.value = Date.now() }, 1000)
    },
    { immediate: true },
  )
  onScopeDispose(stopClock)

  const seen = shallowRef<Map<string, Seen>>(new Map())
  watch(baseRows, (rows) => { seen.value = nextSeen(seen.value, rows, Date.now()) }, { immediate: true })
  const subagents = computed(() => withQuiet(baseRows.value, seen.value, subagentNow.value))

  const showAgentsPanel = computed(() => agentsPanelVisible({
    gateOn: features.allows('run.conductorPanel'),
    workerCount: conductor.anchorWorkerCount.value,
    subagentCount: subagents.value.length,
  }))

  // Whether the run on screen has its agents window open: asked again when the run
  // changes, when a tracked window opens or closes (lib/tray WINDOWS_CHANGED), and
  // when the window found closes (its opener may be gone, so nobody announces it).
  const agentsDetached = ref(false)
  let checkSeq = 0
  const watchedWindows = new Set<string>()
  async function checkAgentsWindow() {
    const seq = ++checkSeq
    const runId = currentRunId.value
    if (IS_AGENTS_WINDOW || !runId) {
      agentsDetached.value = false
      return
    }
    let win: WebviewWindow | null = null
    try {
      win = await WebviewWindow.getByLabel(agentsWindowLabel(runId))
    } catch (e) {
      console.warn('[useRunSubagents] agents window lookup failed', runId, e)
    }
    if (seq !== checkSeq) return
    agentsDetached.value = !!win
    if (!win || watchedWindows.has(win.label)) return
    watchedWindows.add(win.label)
    const label = win.label
    void win.once('tauri://destroyed', () => {
      watchedWindows.delete(label)
      void checkAgentsWindow()
    }).catch(() => watchedWindows.delete(label))
  }
  watch(currentRunId, () => void checkAgentsWindow(), { immediate: true })

  // "Back to main window" in an agents window (UX-121): this screen opens that
  // run's panel, now or once it shows the run (the same request moves it there).
  let dockedPending: string | null = null
  function onAgentsDocked(runId: string) {
    if (IS_AGENTS_WINDOW || !runId) return
    if (currentRunId.value === runId) conductor.setWorkerPanelOpen(true)
    else dockedPending = runId
  }
  watch(currentRunId, (runId) => {
    const step = dockedPanelStep(dockedPending, runId)
    dockedPending = step.pending
    if (step.open) conductor.setWorkerPanelOpen(true)
  })

  const unlisteners: (() => void)[] = []
  let disposed = false
  const keep = (off: () => void) => (disposed ? off() : void unlisteners.push(off))
  listen(WINDOWS_CHANGED, () => void checkAgentsWindow()).then(keep).catch(() => { /* outside the Tauri shell */ })
  listen<AgentsWindowDocked>(AGENTS_WINDOW_DOCKED, (e) => onAgentsDocked(e.payload?.runId ?? ''))
    .then(keep)
    .catch(() => { /* outside the Tauri shell */ })
  onScopeDispose(() => {
    disposed = true
    for (const off of unlisteners.splice(0)) off()
  })
  const agentsPlace = computed(() => agentsPanelPlace({
    visible: showAgentsPanel.value, isAgentsWindow: IS_AGENTS_WINDOW, detached: agentsDetached.value,
  }))
  // Opens the agents window, or brings it forward. Detaching folds this screen's
  // panel to its rail, so it is opened here only to call the window back (UX-120).
  async function detachAgents() {
    const runId = currentRunId.value
    if (!runId || !(await openAgentsWindow(projectId.value, runId))) return
    if (!agentsDetached.value) conductor.setWorkerPanelOpen(false)
    agentsDetached.value = true
  }

  /** The Agent call entry a row comes from: a loaded card, or one only the whole log has. */
  function subagentEntryOf(row: SubagentRow): StreamEntry | undefined {
    if (row.card !== undefined) return entries.value[row.card]
    return row.diskCard !== undefined ? diskEntries.value[row.diskCard] : undefined
  }

  // The sub-agent open in the panel, by row key; another run on screen closes it.
  const openSubagentKey = ref<string | null>(null)
  watch(currentRunId, () => { openSubagentKey.value = null })
  const openSubagent = computed(() => subagents.value.find((r) => r.key === openSubagentKey.value) ?? null)
  function showSubagent(key: string | null) {
    if (key) conductor.setWorkerPanelOpen(true)
    openSubagentKey.value = key
  }

  // StreamLog watches this and opens + scrolls to the card; `seq` re-triggers the same card.
  const agentCardJump = shallowRef<{ card: number; seq: number } | null>(null)
  let jumpSeq = 0
  function jumpToAgentCard(card: number) {
    agentCardJump.value = { card, seq: ++jumpSeq }
  }

  // Stop pressed and the task not gone yet: its button waits (as in TurnStatusBar).
  const stoppingSubagents = ref(new Set<string>())
  watch(subagents, (rows) => {
    const stopping = [...stoppingSubagents.value]
    if (!stopping.length) return
    const running = new Set(rows.filter((r) => isActive(r.state)).map((r) => r.taskId))
    stoppingSubagents.value = new Set(stopping.filter((id) => running.has(id)))
  })
  async function stopSubagent(taskId: string) {
    const runId = currentRunId.value
    if (!runId || stoppingSubagents.value.has(taskId)) return
    stoppingSubagents.value = new Set(stoppingSubagents.value).add(taskId)
    try {
      await runsStore.stopBackgroundTask(runId, taskId)
    } catch (e) {
      const next = new Set(stoppingSubagents.value)
      next.delete(taskId)
      stoppingSubagents.value = next
      toast.error(t('run.turnStatus.stopTaskFailed', { error: backendErrorText(e, t) }))
    }
  }

  return {
    subagents, subagentEntries: entries, subagentChildren: computed(() => groups.value.childrenOf), subagentEntryOf,
    showAgentsPanel, agentsPlace, agentsDetached, detachAgents, openSubagent, showSubagent, agentCardJump, jumpToAgentCard, stoppingSubagents, stopSubagent, subagentNow,
  }
}

export type RunSubagents = ReturnType<typeof useRunSubagents>
