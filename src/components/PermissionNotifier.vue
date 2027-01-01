<script setup lang="ts">
import { computed, onMounted, onBeforeUnmount, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { isPermissionGranted, requestPermission } from '@tauri-apps/plugin-notification'
import { invoke } from '@/lib/tauri'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { getAllWebviewWindows } from '@tauri-apps/api/webviewWindow'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useProjectsStore } from '@/stores/projects'
import { useRunsStore } from '@/stores/runs'
import { useSideChatsStore } from '@/stores/sideChats'
import { useWorkspaceTabsStore } from '@/stores/workspaceTabs'
import { useTabDiscard } from '@/composables/useTabDiscard'
import { runsLeftByRoute } from '@/lib/tabDiscard'
import { useAppSettingsStore } from '@/stores/appSettings'
import type { PermissionRequest } from '@/lib/permissionRequest'
import { parseDesktopNotify } from '@/lib/desktopNotify'
import {
  allowsRunNotification,
  finishedRunKind,
  notificationSound,
  runNotificationText,
  type RunNotificationKind,
} from '@/lib/runNotificationText'
import { newStuckAlerts, type RunAttentionState, type StuckAlert } from '@/lib/stuckNotify'
import { notifyTargetFor, sideChatMainBySide, type NotifyTarget } from '@/lib/sideChatNotify'
import { EVT_SCHEDULE_BLOCKED, EVT_SCHEDULE_FAILED, schedulesRoute } from '@/lib/schedules'
import { logIgnored, logNavError } from '@/lib/globalErrors'

/**
 * Headless, app-wide notifier for pending permission / question requests on runs
 * the user is NOT currently looking at. It renders nothing: in-app, the History
 * list shows an animated attention icon on the waiting run (see RunView), so the
 * only job here is firing a native OS notification when the app is in the
 * background. Clicking it focuses the window and routes to the waiting run, where
 * the in-place permission / question modal is shown. A side chat's prompt
 * notifies as its main session and opens it with the side chat shown
 * (lib/sideChatNotify); its answer stays in the permission window.
 *
 * It also fires a native "session finished" notification when a main run (not a
 * conductor worker) completes a turn while the app window is unfocused; clicking
 * it opens that run the same way.
 *
 * It also fires a "session may be stuck" notification, once per alert, when the
 * backend watchdog says a run's sidecar stopped responding or never started
 * (lib/stuckNotify) — for conductor workers too, since a conductor cannot
 * revive a dead sidecar. A cleared alert notifies nothing.
 *
 * It also fires a "<schedule> did not start" notification when a schedule came
 * due but could not start its session (`schedule:failed`); clicking it opens
 * the Schedules screen at that schedule. A schedule skipped twice in a row
 * because its last session is still running (`schedule:blocked`, once per
 * streak) notifies too; clicking it opens that session.
 *
 * Every kind obeys its `desktop_notify` switch (Settings → Sessions →
 * Notifications), and the text follows the app's language (lib/runNotificationText).
 * On macOS a waiting permission / question plays a different sound from the
 * other kinds; the "Sound" switch off silences them all.
 */

interface PendingRun extends NotifyTarget {
  projectId: string
  request: PermissionRequest
}

const route = useRoute()
const router = useRouter()
const { confirmLeaveFirst } = useTabDiscard()
const { t } = useI18n()
const live = useLiveRunsStore()
const projectsStore = useProjectsStore()
const runsStore = useRunsStore()
const sideChats = useSideChatsStore()
const tabsStore = useWorkspaceTabsStore()
const appSettings = useAppSettingsStore()

// The run currently open in RunView — its request is already shown there.
const activeRunId = computed(() =>
  typeof route.params.runId === 'string' ? route.params.runId : null,
)

// Side run id → main run id, from the prompts' backend flag and the panels open in this app run.
function mainBySide(): Map<string, string> {
  return sideChatMainBySide(live.sessions.values(), sideChats.panels)
}

// The main session of side chat `runId`: the backend marks its prompts (known
// after a restart too), else the panels say so (`bySide`, built once per pass).
function sideOf(runId: string, req: PermissionRequest, bySide = mainBySide()): string | null {
  return req.side_of_run_id ?? bySide.get(runId) ?? null
}

// A side chat's prompt is skipped only while its panel is shown beside its main
// session in the focused window. Focus is read when the list recomputes.
const pending = computed<PendingRun[]>(() => {
  const out: PendingRun[] = []
  const focused = document.hasFocus()
  const bySide = mainBySide()
  live.sessions.forEach((s) => {
    const req = s.permissionQueue[0]
    if (!req) return
    const main = sideOf(s.runId, req, bySide)
    const sideShown = !!main && sideChats.showing(main, s.runId)
    const target = notifyTargetFor({
      runId: s.runId, sideOf: main, activeRunId: activeRunId.value, sideShown, focused,
      shownElsewhere: !!main && sideChats.showingAway(main, s.runId),
    })
    if (target) out.push({ ...target, projectId: s.projectId, request: req })
  })
  return out
})

function projectName(projectId: string): string {
  return projectsStore.projects.find((p) => p.id === projectId)?.name ?? t('runNotify.unknownProject')
}

// Read at notify time, so a switch flipped in Settings applies to the next one.
function allowed(kind: RunNotificationKind): boolean {
  return allowsRunNotification(parseDesktopNotify(appSettings.settings?.desktop_notify), kind)
}

// Which sound `kind` plays (or none, with "Sound" off), read at notify time too.
function soundFor(kind: RunNotificationKind) {
  return notificationSound(parseDesktopNotify(appSettings.settings?.desktop_notify), kind)
}

// The run's metadata (engine, title, conductor). A freshly-spawned run may not
// be in `runMeta` yet — `list_runs` is the only source of `conductor_run_id`.
async function runMetaFor(runId: string, projectId: string) {
  let meta = runsStore.runMeta.get(runId)
  if (!meta) {
    await runsStore.refreshMeta(projectId).catch((err) => logIgnored('permission.refreshRuns', err))
    meta = runsStore.runMeta.get(runId)
  }
  return meta
}

/** False when the user kept the screen (Cancel on unsaved edits). */
async function navigateToRun(projectId: string, runId: string): Promise<boolean> {
  const to = { name: 'project-run-detail', params: { projectId, runId } }
  // Unsaved file edits on screen: ask before the tab moves, so Cancel leaves it be.
  const drop = await confirmLeaveFirst(runsLeftByRoute(router.currentRoute.value, to))
  if (!drop) return false
  // Register/open the project's workspace tab BEFORE routing — the run
  // workspace is keyed by projectId and driven by the tabs store, so a bare
  // router.push lands on an empty view when the tab isn't open yet.
  tabsStore.open(projectId, runId)
  drop()
  router.push(to).catch((err) => logNavError('permission.openRun', err))
  return true
}

// A side chat's prompt opens its main session, then shows the side chat there.
async function openFromNotification(projectId: string, runId: string, sideRunId?: string) {
  if ((await navigateToRun(projectId, runId)) && sideRunId) sideChats.reveal(runId, sideRunId)
}

// --- Native OS notifications ---------------------------------------------

let permissionGranted = false
let unlistenClick: UnlistenFn | null = null
let unlistenScheduleFailed: UnlistenFn | null = null
let unlistenScheduleClick: UnlistenFn | null = null
let unlistenScheduleBlocked: UnlistenFn | null = null
let unlistenLimitSkipped: UnlistenFn | null = null
let unsubscribeDone: (() => void) | null = null
let unsubscribeReminder: (() => void) | null = null
const notified = new Set<string>()
let stuckNotified = new Set<string>()

// Native "session finished" notification. Skipped when the window is focused
// (the Active runs dock already shows it), for runs the user stopped (a quota
// stop, `endReason`, still notifies), and for conductor workers (only the main
// run). A turn a limit stopped (AC-23, `reason`) says why instead of the
// session title.
async function notifyRunFinished(
  runId: string,
  projectId: string,
  status: string,
  reason?: string,
  endReason?: string,
) {
  const kind = finishedRunKind(status, endReason)
  if (!permissionGranted || !kind || !allowed(kind)) return
  // A side chat answers in its panel; opening the hidden run from a notification leads nowhere useful.
  if (sideChats.ids.has(runId)) return
  try {
    // Any app window counts (a popped-out session window, …).
    const wins = await getAllWebviewWindows()
    const focused = await Promise.all(wins.map((w) => w.isFocused().catch(() => false)))
    if (focused.some(Boolean)) return
  } catch {
    // Can't tell — fall through and notify.
  }
  const meta = await runMetaFor(runId, projectId)
  if (meta?.conductor_run_id) return
  const text = runNotificationText({
    kind,
    engine: meta?.engine,
    project: projectName(projectId),
    title: meta?.title,
    reason,
    t,
  })
  invoke('show_run_finished_notification', {
    ...text,
    projectId,
    runId,
    openLabel: t('runNotify.open'),
    sound: soundFor(kind),
  }).catch(() => {
    // ignore — the Active runs dock still shows it in-app
  })
}

// "Needs you" notification for a waiting permission / question. The approval
// window and the phone push do not depend on it. A side chat's names its main
// session (`target.runId`), whose metadata it reads.
async function notifyNeedsYou(projectId: string, target: NotifyTarget, req: PermissionRequest, reminder: boolean) {
  const meta = await runMetaFor(target.runId, projectId)
  const sideChat = target.sideRunId ? { session: meta?.title?.trim() || projectName(projectId) } : null
  const text = runNotificationText({
    kind: 'needs_you',
    engine: meta?.engine,
    project: projectName(projectId),
    request: req,
    reminder,
    sideChat,
    t,
  })
  // Fire via the native Rust command so notification clicks route back to
  // this run (the plugin's sendNotification has no working desktop click).
  invoke('show_permission_notification', {
    ...text,
    projectId,
    runId: target.runId,
    sideRunId: target.sideRunId,
    openLabel: t('runNotify.open'),
    sound: soundFor('needs_you'),
  }).catch(() => {
    // ignore — the History attention icon and the in-app banner still cover it
  })
}

// The backend watchdog says a prompt has been waiting a long time: re-fire the
// native notification (unless the app is in front of the user — the in-app
// banner and window already show it). The prompt itself is never auto-answered.
async function remindPermission(projectId: string, runId: string, req: PermissionRequest) {
  if (!permissionGranted || !allowed('needs_you')) return
  try {
    const wins = await getAllWebviewWindows()
    const focused = await Promise.all(wins.map((w) => w.isFocused().catch(() => false)))
    if (focused.some(Boolean)) return
  } catch {
    // Can't tell — fall through and notify.
  }
  // No run is "on screen" here: the focus check above already decided.
  const target = notifyTargetFor({ runId, sideOf: sideOf(runId, req), activeRunId: null, sideShown: false, focused: false })
  if (target) await notifyNeedsYou(projectId, target, req, true)
}

// "Session may be stuck" notification for one watchdog alert. Unlike a finished
// turn, a conductor worker is not skipped.
async function notifyStuck(alert: StuckAlert) {
  try {
    const wins = await getAllWebviewWindows()
    const focused = await Promise.all(wins.map((w) => w.isFocused().catch(() => false)))
    if (focused.some(Boolean)) return
  } catch {
    // Can't tell — fall through and notify.
  }
  const meta = await runMetaFor(alert.runId, alert.projectId)
  const text = runNotificationText({
    kind: 'stuck',
    engine: meta?.engine,
    project: projectName(alert.projectId),
    alert: alert.kind,
    t,
  })
  invoke('show_run_finished_notification', {
    ...text,
    projectId: alert.projectId,
    runId: alert.runId,
    openLabel: t('runNotify.open'),
    sound: soundFor('stuck'),
  }).catch(() => {
    // ignore — the session banner and the Active runs dock mark still show it
  })
}

// "Schedule did not start" notification. Sent focused or not: a schedule runs
// while nobody is around, and no window shows this failure.
function notifyScheduleFailed(scheduleId: string | null, name: string, message: string, paused: boolean) {
  if (!permissionGranted || !allowed('schedule')) return
  const text = runNotificationText({ kind: 'schedule', project: '', schedule: name, reason: message, paused, t })
  invoke('show_schedule_failed_notification', {
    ...text,
    scheduleId,
    openLabel: t('runNotify.open'),
    sound: soundFor('schedule'),
  }).catch(() => {
    // ignore — the Schedules screen still shows the error on the schedule's row
  })
}

// "Schedule skipped twice" notification: its click opens the session that
// blocks it, like a finished run's. Sent focused or not, like a failed one.
interface ScheduleBlocked { schedule_id?: string; project_id?: string; name?: string; run_id?: string }
function notifyScheduleBlocked(e: ScheduleBlocked) {
  if (!permissionGranted || !allowed('schedule_blocked') || !e.project_id || !e.run_id) return
  invoke('show_run_finished_notification', {
    ...runNotificationText({ kind: 'schedule_blocked', project: '', schedule: e.name ?? '', t }),
    projectId: e.project_id,
    runId: e.run_id,
    openLabel: t('runNotify.open'),
    sound: soundFor('schedule_blocked'),
  }).catch(() => {
    // ignore — the Schedules screen still shows the skips
  })
}

// TR-06: an armed "continue when the quota resets" that did not go out (budget
// guard, resume or send error). Sent focused or not, like a failed turn's: it
// fired while nobody was typing. A skip the user caused stays silent.
interface LimitSkipped { run_id?: string; project_id?: string; title?: string | null; reason?: string }
function notifyLimitSkipped(e: LimitSkipped) {
  if (!permissionGranted || !allowed('failed') || !e.run_id || !e.project_id) return
  const reason = t(
    e.reason === 'budget' ? 'limitResume.reasonBudget'
      : e.reason === 'mode_unknown' ? 'limitResume.reasonModeUnknown'
        : 'limitResume.reasonFailed',
  )
  invoke('show_run_finished_notification', {
    title: t('limitResume.skippedTitle'),
    body: t('limitResume.skippedBody', { title: e.title || projectName(e.project_id), reason }),
    projectId: e.project_id,
    runId: e.run_id,
    openLabel: t('runNotify.open'),
    sound: soundFor('failed'),
  }).catch(() => {
    // ignore — the session's composer no longer shows the arm
  })
}

onMounted(async () => {
  try {
    permissionGranted = await isPermissionGranted()
    if (!permissionGranted) {
      permissionGranted = (await requestPermission()) === 'granted'
    }
  } catch {
    permissionGranted = false
  }

  unsubscribeDone = live.onAnyDone((runId, projectId, status, reason, endReason) => {
    void notifyRunFinished(runId, projectId, status, reason, endReason)
  })
  unsubscribeReminder = live.onPermissionReminder((runId, projectId, req) => {
    void remindPermission(projectId, runId, req)
  })

  // Click handling is done natively (see src-tauri notifications.rs): the plugin's
  // `onAction` never fires on desktop, so the Rust side emits this event carrying
  // the run identity when the user clicks the notification.
  try {
    unlistenClick = await listen<{ projectId?: string; runId?: string; sideRunId?: string }>(
      'permission-notification-clicked',
      (e) => {
        const { projectId, runId, sideRunId } = e.payload ?? {}
        getCurrentWindow()
          .setFocus()
          .catch((err) => logIgnored('permission.focusOnRun', err))
        if (projectId && runId) {
          void openFromNotification(projectId, runId, sideRunId)
        }
      },
    )
  } catch {
    unlistenClick = null
  }

  try {
    unlistenScheduleFailed = await listen<{ schedule_id?: string; name?: string; message?: string; paused?: boolean }>(
      EVT_SCHEDULE_FAILED,
      (e) => {
        const p = e.payload ?? {}
        notifyScheduleFailed(p.schedule_id ?? null, p.name ?? '', p.message ?? '', p.paused === true)
      },
    )
    unlistenScheduleBlocked = await listen<ScheduleBlocked>(EVT_SCHEDULE_BLOCKED, (e) => notifyScheduleBlocked(e.payload ?? {}))
    unlistenLimitSkipped = await listen<LimitSkipped>('limit_resume:skipped', (e) => notifyLimitSkipped(e.payload ?? {}))
    unlistenScheduleClick = await listen<{ scheduleId?: string }>('schedule-failed-notification-clicked', (e) => {
      getCurrentWindow()
        .setFocus()
        .catch((err) => logIgnored('permission.focusOnSchedule', err))
      router.push(schedulesRoute(e.payload?.scheduleId)).catch((err) => logNavError('permission.openSchedule', err))
    })
  } catch {
    // Can't listen — the Schedules screen still shows the error.
  }
})

onBeforeUnmount(() => {
  unlistenClick?.()
  unlistenClick = null
  unlistenScheduleFailed?.()
  unlistenScheduleFailed = null
  unlistenScheduleClick?.()
  unlistenScheduleClick = null
  unlistenScheduleBlocked?.()
  unlistenScheduleBlocked = null
  unlistenLimitSkipped?.()
  unlistenLimitSkipped = null
  unsubscribeDone?.()
  unsubscribeDone = null
  unsubscribeReminder?.()
  unsubscribeReminder = null
})

// Fire a native notification once per new pending request (not on the run the
// user is already viewing). Prune ids that have left every queue so the same
// request can re-alert only if it genuinely reappears. A request that arrives
// while "Needs you" is off is still marked, so turning it back on does not
// replay it.
watch(
  pending,
  (list) => {
    const allPendingIds = new Set<string>()
    live.sessions.forEach((s) => {
      for (const r of s.permissionQueue) allPendingIds.add(r.request_id)
    })
    for (const id of [...notified]) {
      if (!allPendingIds.has(id)) notified.delete(id)
    }

    if (!permissionGranted) return
    const on = allowed('needs_you')
    for (const p of list) {
      const id = p.request.request_id
      if (notified.has(id)) continue
      notified.add(id)
      if (on) void notifyNeedsYou(p.projectId, p, p.request, false)
    }
  },
  { deep: true },
)

const attentionByRun = computed<RunAttentionState[]>(() => {
  const out: RunAttentionState[] = []
  live.sessions.forEach((s) => out.push({ runId: s.runId, projectId: s.projectId, attention: s.attention }))
  return out
})

// One notification per stuck alert. An alert raised while the window is
// focused or "May be stuck" is off is still marked, so it never fires later.
watch(attentionByRun, (runs) => {
  const { fresh, notified: next } = newStuckAlerts(runs, stuckNotified)
  stuckNotified = next
  if (!fresh.length || !permissionGranted || !allowed('stuck')) return
  for (const alert of fresh) void notifyStuck(alert)
})
</script>

<template>
  <!-- Headless: the in-app signal is the animated icon in RunView's History list. -->
  <span hidden aria-hidden="true" />
</template>
