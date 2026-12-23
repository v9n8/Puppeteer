// The main window's timer for messages held by the quota (SE-15): wires the
// rules in lib/queueWatch to the stores and the IPC. Only the main window runs
// it (useMainWindowEvents), so a pop-out never fires a schedule; a fired one is
// sent by whoever sends the run's due queue (the composer showing it, else
// `autoSend`), once.
import { onBeforeUnmount, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { isPermissionGranted } from '@tauri-apps/plugin-notification'
import { invoke } from '@/lib/tauri'
import { timeLabel, type LimitResumeInfo } from '@/lib/limitResume'
import { createQueueWatch, pendingResets, resolveReset, WATCH_FIRST_CHECK_MS, WATCH_TICK_MS } from '@/lib/queueWatch'
import { runBudgetStatus } from '@/lib/runBudget'
import { resolveRunProjects } from '@/lib/runReconcile'
import { isRunningNow } from '@/lib/steerReturn'
import { runDisplayName } from '@/lib/tray'
import { parseDesktopNotify } from '@/lib/desktopNotify'
import { allowsRunNotification, notificationSound } from '@/lib/runNotificationText'
import { useToast } from '@/composables/useToast'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useBudgetStore } from '@/stores/budget'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useMessageQueueStore } from '@/stores/messageQueue'
import { useProjectsStore } from '@/stores/projects'
import { useRunsStore } from '@/stores/runs'
import type { useQueueAutoSend } from './useQueueAutoSend'

export function useQueueWatch(autoSend: ReturnType<typeof useQueueAutoSend>) {
  const { t, locale } = useI18n()
  const { toast } = useToast()
  const queueStore = useMessageQueueStore()
  const live = useLiveRunsStore()
  const runsStore = useRunsStore()
  const projectsStore = useProjectsStore()
  const budget = useBudgetStore()
  const appSettings = useAppSettingsStore()
  const startedAt = Date.now()

  const projectOf = (runId: string) =>
    live.sessions.get(runId)?.projectId ?? runsStore.runMeta.get(runId)?.project_id ?? null

  async function engineOf(runId: string, projectId: string): Promise<string> {
    const known = () => runsStore.runMeta.get(runId)?.engine ?? runsStore.runs.find((r) => r.id === runId)?.engine
    if (!known()) await runsStore.refreshMeta(projectId)
    const engine = known()
    if (!engine) throw new Error('the session was not found')
    return engine
  }

  // Told focused or not, like TR-06's skipped continue: it happened while nobody was typing.
  async function notify(runId: string, projectId: string, body: string) {
    const settings = parseDesktopNotify(appSettings.settings?.desktop_notify)
    if (document.hasFocus() || !allowsRunNotification(settings, 'failed') || !(await isPermissionGranted())) return
    await invoke('show_run_finished_notification', {
      title: t('queueWatch.stillOverTitle'), body, projectId, runId, openLabel: t('runNotify.open'),
      sound: notificationSound(settings, 'failed'),
    })
  }

  const queueWatch = createQueueWatch({
    queue: queueStore,
    isRunning: (runId) => isRunningNow(live.get(runId)?.status, runsStore.runs, runId),
    projectOf,
    async learnProjects(runIds) {
      if (!projectsStore.projects.length) await projectsStore.fetchProjects()
      await resolveRunProjects(
        runIds, (id) => projectOf(id) ?? undefined, projectsStore.projects.map((p) => p.id),
        (projectId) => runsStore.refreshMeta(projectId).catch((e) => console.warn('[queueWatch] session list failed', projectId, e)),
      )
    },
    async resetOf(runId, projectId) {
      const engine = await engineOf(runId, projectId)
      return resolveReset({
        limitResume: () => invoke<LimitResumeInfo>('get_limit_resume', { runId }),
        budget: () => runBudgetStatus(engine, runId, projectId),
      }, Date.now())
    },
    cancelArm(runId) {
      invoke('cancel_limit_resume', { runId }).catch((e) => console.warn('[queueWatch] could not cancel the continue', runId, e))
    },
    send: (runId, projectId) => autoSend.turnEnded(runId, projectId, 'done'),
    tell(kind, runId, projectId, at) {
      const session = runDisplayName(runId, projectId).name
      const body = kind === 'over'
        ? t('queueWatch.stillOver', { session })
        : t('queueWatch.late', { session, time: timeLabel(at, locale.value) })
      toast.error(body)
      if (kind === 'over') notify(runId, projectId, body).catch((e) => console.warn('[queueWatch] notification failed', e))
    },
    ready: () => Date.now() - startedAt >= WATCH_FIRST_CHECK_MS && !budget.refreshingPlan && !budget.refreshingCodexPlan,
    now: () => Date.now(),
  })

  const tick = () => { void queueWatch.tick() }
  const onVisible = () => { if (document.visibilityState === 'visible') tick() }
  let timer: ReturnType<typeof setInterval> | null = null
  let unlisten: UnlistenFn | null = null
  let stopped = false

  // A chip held for the budget gets its "Sends at" without waiting for the minute.
  const stopPending = watch(
    () => pendingResets(queueStore.queues).map((p) => `${p.runId}:${p.itemId}:${p.kind}`).join('|'),
    (key) => { if (key) void queueWatch.reconcile() },
  )

  async function start() {
    timer = setInterval(tick, WATCH_TICK_MS)
    // A machine waking from sleep shows the window again or focuses it: check at once.
    document.addEventListener('visibilitychange', onVisible)
    window.addEventListener('focus', tick)
    setTimeout(tick, WATCH_FIRST_CHECK_MS)
    void queueWatch.reconcile()
    try {
      const off = await listen<{ run_id?: string }>('limit_resume:changed', (e) => {
        if (e.payload?.run_id) queueWatch.limitResumeChanged(e.payload.run_id)
      })
      if (stopped) off()
      else unlisten = off
    } catch (e) {
      console.warn('[queueWatch] limit_resume:changed not heard', e)
    }
  }

  function stop() {
    stopped = true
    if (timer) clearInterval(timer)
    timer = null
    document.removeEventListener('visibilitychange', onVisible)
    window.removeEventListener('focus', tick)
    stopPending()
    unlisten?.()
    unlisten = null
  }
  onBeforeUnmount(stop)

  return { start }
}
