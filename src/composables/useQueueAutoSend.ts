// The main window's background send of queued messages (UX-172): wires the
// rules in lib/queueAutoSend to the stores and the IPC. Call in setup of the
// main window (useMainWindowEvents), which hands it every run's turn end.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { invoke } from '@/lib/tauri'
import { composerShowsRun, composerWindowLabel } from '@/lib/quoteAppend'
import { createQueueAutoSend } from '@/lib/queueAutoSend'
import { resumeArgsOf } from '@/lib/queuedPicks'
import { runBudgetIsOver } from '@/lib/runBudget'
import { prReferenceBlocks, usableCachedPrs } from '@/lib/prMentions'
import { projectSessions, sessionReferenceBlocks } from '@/lib/sessionMentions'
import { isRunningNow } from '@/lib/steerReturn'
import { runDisplayName } from '@/lib/tray'
import type { StreamEntry } from '@/lib/streamEvents'
import { useComposerDelivery } from '@/components/sessions/useComposerDelivery'
import { sessionsWithSideChats } from '@/components/sessions/useSideChatRefs'
import { useToast } from '@/composables/useToast'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useFeaturesStore } from '@/stores/features'
import { useMessageQueueStore } from '@/stores/messageQueue'
import { useMyPrsStore } from '@/stores/myPrs'
import { usePrInboxStore } from '@/stores/prInbox'
import { useProjectsStore } from '@/stores/projects'
import { useRunsStore, type RunRecord } from '@/stores/runs'

export function useQueueAutoSend() {
  const { t } = useI18n()
  const { toast } = useToast()
  const queueStore = useMessageQueueStore()
  const live = useLiveRunsStore()
  const runsStore = useRunsStore()
  const prInbox = usePrInboxStore()
  const myPrs = useMyPrsStore()
  const projectStore = useProjectsStore()
  const features = useFeaturesStore()
  // The PRs a queued message names get the composer's reference block; both
  // lists only read the backend's cached round.
  void prInbox.startSync()
  void myPrs.startSync()

  // The run's row in the session list follows its live status, as the composer's resume does.
  function setRunStatus(runId: string, status: RunRecord['status']) {
    const run = runsStore.runs.find((r) => r.id === runId)
    if (run) run.status = status
  }

  // A follow-up of a session that ended: no composer, no steer. Quote cards are
  // saved with the send; the run's view loads them when it is opened.
  const { deliver } = useComposerDelivery({
    live, runsStore, currentRunId: ref(null), noteSentQuotes: () => {}, loadQuotes: () => {},
    async resume(id, prompt, _runEngine, override, picks) {
      // Never without picks: a resume without a mode falls back to a default that may be looser.
      if (!picks) throw new Error('no stored picks')
      const before = runsStore.runs.find((r) => r.id === id)?.status ?? 'done'
      live.setStatus(id, 'running')
      setRunStatus(id, 'running')
      const a = resumeArgsOf(picks, prompt)
      await runsStore.resumeRun(id, a.permissionMode, a.model, override, a.effort, a.style).catch((e) => {
        live.setStatus(id, before)
        setRunStatus(id, before)
        throw e
      })
    },
  })

  async function runEngine(runId: string, projectId: string): Promise<string> {
    const known = () => runsStore.runMeta.get(runId)?.engine ?? runsStore.runs.find((r) => r.id === runId)?.engine
    if (!known()) await runsStore.refreshMeta(projectId)
    const engine = known()
    if (!engine) throw new Error('the session was not found')
    return engine
  }

  return createQueueAutoSend({
    queue: queueStore,
    async ownsQueue(runId) {
      try {
        return getCurrentWebviewWindow().label === (await composerWindowLabel(runId))
      } catch {
        return false // outside the Tauri shell: nothing to send through
      }
    },
    composerShowsRun,
    runEngine,
    budgetIsOver: runBudgetIsOver,
    readImage: async (path) => (await invoke<{ data: string }>('read_file_base64', { path })).data,
    isRunning: (runId) => isRunningNow(live.get(runId)?.status, runsStore.runs, runId),
    async send(runId, projectId, { message, prompt, engine, picks }) {
      await live.startListening(runId, projectId)
      // Not pushed into the timeline: the backend echoes the prompt to every
      // window following the run (RT-06), as for a send from another device.
      const sent: StreamEntry = { kind: 'user', text: prompt }
      await deliver(runId, {
        prompt, images: message.images, quotes: message.quotes, override: false, steer: false, running: false, sent,
        runEngine: engine, picks,
      })
    },
    sessionName: (runId, projectId) => runDisplayName(runId, projectId).name,
    toastError: (text) => toast.error(text),
    t: (key, params) => (params ? t(key, params) : t(key)),
    // The session's own side chats resolve too (SE-40), its panel opened or not; chips first (SE-46).
    referenceBlocks: async (projectId, text, runId, sideChats = []) => [
      ...prReferenceBlocks(
        text, usableCachedPrs(features.isOn('code_hosting.pr_inbox'), prInbox.items, myPrs.items), projectStore.projects.find((p) => p.id === projectId),
      ),
      ...sessionReferenceBlocks(
        text, await sessionsWithSideChats(projectSessions(runsStore.runMeta.values(), projectId, runId), runId, text, sideChats), sideChats,
      ),
    ],
  })
}
