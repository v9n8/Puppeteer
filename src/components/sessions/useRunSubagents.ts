// The sub-agent section of the agents panel (UX-111): the run on screen's
// sub-agents (lib/subagentList), which one is open in the panel, Stop for a
// background one, and the request that scrolls the transcript to an Agent card.
// It reads the entries the log pane shows (the on-disk log when one is open,
// else the live ones), like the turn status bar (useTurnStatus); viewing a
// worker in-place, they are that worker's. Part of the RunView split
// (see useRunSession.ts).
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { agentsPanelVisible } from '@/lib/agentsPanel'
import { subagentGroups } from '@/lib/subagentGroups'
import { subagentRows } from '@/lib/subagentList'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunConductor } from './useRunConductor'
import type { RunLog } from './useRunLog'

export function useRunSubagents(core: RunSessionCore, conductor: RunConductor, log: RunLog) {
  const { t, runsStore, features, toast, session, liveEntries, currentStatus, currentRunId } = core
  const { isViewingHistory, historyEntries } = log

  const entries = computed(() => (isViewingHistory.value ? historyEntries.value : liveEntries.value))
  const subagentsLive = computed(() => !isViewingHistory.value && currentStatus.value === 'running')
  // One grouping pass per entries change, as StreamLog's own.
  const groups = computed(() => subagentGroups(entries.value))
  const subagents = computed(() => subagentRows(entries.value, groups.value, {
    live: subagentsLive.value,
    bgTasks: subagentsLive.value ? session.value?.background?.tasks ?? [] : [],
  }))
  const showAgentsPanel = computed(() => agentsPanelVisible({
    gateOn: features.allows('run.conductorPanel'),
    workerCount: conductor.anchorWorkerCount.value,
    subagentCount: subagents.value.length,
  }))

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
    const running = new Set(rows.filter((r) => r.state === 'running').map((r) => r.taskId))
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
      toast.error(t('run.turnStatus.stopTaskFailed', { error: String(e) }))
    }
  }

  // A 1 s clock, only while a running row counts from its start.
  const subagentNow = ref(Date.now())
  let timer: ReturnType<typeof setInterval> | null = null
  const stopClock = () => {
    if (timer) clearInterval(timer)
    timer = null
  }
  watch(
    () => subagents.value.some((r) => r.state === 'running' && r.startedAt !== undefined),
    (ticking) => {
      stopClock()
      if (!ticking) return
      subagentNow.value = Date.now()
      timer = setInterval(() => { subagentNow.value = Date.now() }, 1000)
    },
    { immediate: true },
  )
  onScopeDispose(stopClock)

  return {
    subagents, subagentEntries: entries, subagentChildren: computed(() => groups.value.childrenOf), showAgentsPanel, openSubagent, showSubagent,
    agentCardJump, jumpToAgentCard, stoppingSubagents, stopSubagent, subagentNow,
  }
}

export type RunSubagents = ReturnType<typeof useRunSubagents>
