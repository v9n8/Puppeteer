// The rail's Sync button (UX-133): mirror the Claude / Codex sessions started
// outside Puppeteer (CLI, desktop app, VS Code) on demand. The same reconcile
// runs on project open and the watcher follows the stores live; this is the
// manual fallback for when neither caught a change. Unlike the silent run on
// open, it reports what it did and any error. It also re-sorts History by last
// activity (UX-170), which background refreshes leave as it was; with both
// mirrors off that is all it does.
import { computed, ref } from 'vue'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunLog } from './useRunLog'

const CLAUDE_MIRROR = 'sessions.mirror_claude'
const CODEX_MIRROR = 'sessions.mirror_codex'

type Deps = Pick<RunSessionCore, 't' | 'runsStore' | 'live' | 'features' | 'toast' | 'projectId' | 'currentRunId'>
  & Pick<RunLog, 'loadRunLog'>

export function useSessionSync(s: Deps) {
  const syncingSessions = ref(false)
  // With both mirrors off the reconcile reads nothing, so only the re-sort is on offer.
  const canSyncSessions = computed(() => s.features.isOn(CLAUDE_MIRROR) || s.features.isOn(CODEX_MIRROR))
  const syncTitle = computed(() => (canSyncSessions.value ? s.t('run.syncSessionsTitle') : s.t('run.resortSessionsTitle')))

  async function syncSessions() {
    if (syncingSessions.value) return
    if (!canSyncSessions.value) {
      s.runsStore.sortRuns()
      return
    }
    const projectId = s.projectId.value
    syncingSessions.value = true
    try {
      const results = await Promise.allSettled([
        s.runsStore.reconcileClaudeSessions(projectId),
        s.runsStore.reconcileCodexSessions(projectId),
      ])
      let changed = 0
      const errors: string[] = []
      for (const r of results) {
        if (r.status === 'fulfilled') changed += r.value
        else errors.push(String(r.reason))
      }
      if (changed > 0) {
        await s.runsStore.fetchRuns(projectId)
        // The command path emits no `sessions:changed`, so reload the viewed
        // log here; a running session's live stream owns its log.
        const id = s.currentRunId.value
        if (id && s.live.get(id)?.status !== 'running') {
          await s.loadRunLog(id, { preferDisk: true, force: true })
        }
      }
      if (errors.length) s.toast.error(s.t('run.syncSessionsFailed', { error: errors.join('\n') }))
      else if (changed > 0) s.toast.success(s.t('run.syncSessionsDone', { n: changed }, changed))
      else s.toast.info(s.t('run.syncSessionsUpToDate'))
    } finally {
      s.runsStore.sortRuns()
      syncingSessions.value = false
    }
  }

  return { syncingSessions, canSyncSessions, syncTitle, syncSessions }
}
