// A sub-agent's own transcript for the agents panel's detail (UX-113), read
// while `wanted` says the loaded log lacks what the detail shows: its steps
// (card outside the loaded part) or the final answer of a background agent
// that did not hand one back. Read again when its state or tool count moves,
// and every 10 s while it runs, since a row with no card gets no progress.
import { onScopeDispose, ref, shallowRef, watch } from 'vue'
import { parseStreamLogWindow, type StreamEntry } from '@/lib/streamEvents'
import { isActive, type SubagentRow } from '@/lib/subagentList'
import { visibleInterval } from '@/lib/visibleInterval'
import { backendErrorText } from '@/lib/backendError'
import { useRunSession } from './useRunSession'

const POLL_MS = 10_000

export function useSubagentTranscript(row: () => SubagentRow, wanted: () => boolean) {
  const { t, runsStore, currentRunId } = useRunSession()
  const entries = shallowRef<StreamEntry[]>([])
  const loading = ref(false)
  const error = ref('')
  let seq = 0

  async function load() {
    const runId = currentRunId.value
    const taskId = row().taskId
    if (!runId || !taskId) return
    const mine = ++seq
    loading.value = !entries.value.length
    try {
      const records = await runsStore.getSubagentTranscript(runId, taskId)
      if (mine !== seq) return
      entries.value = parseStreamLogWindow(records).entries
      error.value = ''
    } catch (e) {
      if (mine === seq) error.value = backendErrorText(e, t)
    } finally {
      if (mine === seq) loading.value = false
    }
  }

  // Another sub-agent: drop the last one's steps before reading its own.
  watch(() => [currentRunId.value, row().taskId].join('|'), () => {
    entries.value = []
    error.value = ''
  })
  watch(
    () => (wanted() ? [currentRunId.value, row().taskId, row().state, row().toolUses].join('|') : ''),
    (key) => {
      if (key) void load()
      else seq++
    },
    { immediate: true },
  )

  let stopTimer: (() => void) | null = null
  const stopPoll = () => {
    stopTimer?.()
    stopTimer = null
  }
  watch(() => wanted() && isActive(row().state), (on) => {
    stopPoll()
    if (on) stopTimer = visibleInterval(() => void load(), POLL_MS)
  }, { immediate: true })
  onScopeDispose(stopPoll)

  return { entries, loading, error }
}
