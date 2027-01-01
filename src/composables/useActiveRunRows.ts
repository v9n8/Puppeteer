// Rows of the Active runs dock, shared by the dock, the popup and the rail icon:
// which runs are listed (running, blocked on input, or finished and unseen),
// how a conductor swallows its workers, the row labels, and opening a run.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useRunsStore } from '@/stores/runs'
import { useProjectsStore } from '@/stores/projects'
import { useWorkspaceTabsStore } from '@/stores/workspaceTabs'
import { useTabDiscard } from '@/composables/useTabDiscard'
import { runsLeftByRoute } from '@/lib/tabDiscard'
import { QUOTA_END_REASON } from '@/lib/runNotificationText'
import { limitStopKey } from '@/lib/interruptedRuns'
import { hasStuckAlert } from '@/lib/stuckNotify'
import { foldSideChatPending, sideChatMainBySide } from '@/lib/sideChatNotify'
import { logNavError } from '@/lib/globalErrors'
import { useSideChatsStore } from '@/stores/sideChats'

export interface DockRow {
  runId: string
  projectId: string
  status: string
  pending: number
  /** Finished run the user hasn't opened yet — shows a "done" notification. */
  done: boolean
  /** Orchestration role from the run metadata ('conductor' | null). */
  role: string | null
  /** Id of the conductor that spawned this run, when it is a worker. */
  conductorRunId: string | null
  /** Why the run ended when the user did not end it (`run:done.end_reason`). */
  endReason: string | null
  /** The watchdog says the sidecar stopped responding or never started. */
  stuck: boolean
}

export interface DisplayRow {
  row: DockRow
  /** True for a conductor that owns at least one active worker. */
  isGroup: boolean
  /** Active workers owned by this conductor (badge on the row). */
  workerCount: number
}

export function useActiveRunRows() {
  const route = useRoute()
  const router = useRouter()
  const { t } = useI18n()
  const live = useLiveRunsStore()
  const runsStore = useRunsStore()
  const projectsStore = useProjectsStore()
  const tabsStore = useWorkspaceTabsStore()
  const sideChats = useSideChatsStore()
  const { confirmLeaveFirst } = useTabDiscard()

  const rows = computed<DockRow[]>(() => {
    const out: DockRow[] = []
    for (const s of live.sessions.values()) {
      const pending = s.permissionQueue.length
      // Keep a row while running, while blocked on a permission, OR while a
      // finished run still has an unseen "done" notification.
      // Workers never keep a "done" row — only their conductor notifies.
      const meta = runsStore.runMeta.get(s.runId)
      const notifyDone = s.notifyDone && !meta?.conductor_run_id
      if (s.status === 'running' || pending > 0 || notifyDone) {
        out.push({
          runId: s.runId,
          projectId: s.projectId,
          status: s.status,
          pending,
          done: notifyDone && s.status !== 'running',
          role: meta?.role ?? null,
          conductorRunId: meta?.conductor_run_id ?? null,
          endReason: s.endReason,
          stuck: hasStuckAlert(s.attention),
        })
      }
    }
    // A side chat (TU-09) is asked in its session's panel, never opened from the
    // dock: its prompts wait on its main session's row.
    const mainBySide = sideChatMainBySide(live.sessions.values(), sideChats.panels)
    const folded = foldSideChatPending(out, mainBySide, (runId, projectId) => ({
      runId, projectId, status: live.sessions.get(runId)?.status ?? 'done', pending: 0, done: false,
      role: null, conductorRunId: null, endReason: null, stuck: false,
    }))
    // Order: awaiting permission first, then finished notifications, then running.
    return folded.sort(
      (a, b) => Number(b.pending > 0) - Number(a.pending > 0) || Number(b.done) - Number(a.done),
    )
  })

  const waitingCount = computed(() => rows.value.filter((r) => r.pending > 0).length)
  const doneCount = computed(() => rows.value.filter((r) => r.done).length)

  // ── Conductor grouping (conductor → workers) ───────────────────────────────
  // Workers are NEVER listed on their own in the dock: a conductor is the single
  // unit the user tracks here. Every worker spawned by a conductor is folded into
  // that conductor's row, which aggregates the workers' state (a running worker
  // keeps the conductor "running"; a worker awaiting permission floats the
  // conductor and lights its Review badge). A finished worker raises no "done"
  // notification of its own — the conductor's finish is the one that counts.
  // Clicking the conductor opens its session, where the worker sidebar lists the
  // individual workers. Grouping is purely a display concern: the row opens the
  // conductor's own run.id.
  // Flattened view of `rows`: normal sessions and conductors only. A conductor's
  // workers are merged into its row rather than emitted separately.
  const displayRows = computed<DisplayRow[]>(() => {
    const base = rows.value

    // Workers grouped by the conductor that spawned them.
    const workersByParent = new Map<string, DockRow[]>()
    for (const r of base) {
      if (r.conductorRunId) {
        const list = workersByParent.get(r.conductorRunId) ?? []
        list.push(r)
        workersByParent.set(r.conductorRunId, list)
      }
    }
    const groupIds = new Set(workersByParent.keys())

    type Top =
      | { kind: 'group'; id: string; header: DockRow; workers: DockRow[] }
      | { kind: 'single'; row: DockRow }

    const tops: Top[] = []
    const seenGroups = new Set<string>()
    for (const r of base) {
      // A worker owned by a conductor never appears on its own — it's merged in.
      if (r.conductorRunId && groupIds.has(r.conductorRunId)) continue
      if (groupIds.has(r.runId)) {
        tops.push({ kind: 'group', id: r.runId, header: r, workers: workersByParent.get(r.runId)! })
        seenGroups.add(r.runId)
      } else {
        tops.push({ kind: 'single', row: r })
      }
    }
    // A conductor can finish its own turn while its workers keep running, so it
    // won't have an active row — synthesize one from the cached metadata so those
    // workers still report under the conductor instead of vanishing.
    for (const id of groupIds) {
      if (seenGroups.has(id)) continue
      const workers = workersByParent.get(id)!
      const meta = runsStore.runMeta.get(id)
      tops.push({
        kind: 'group',
        id,
        header: {
          runId: id,
          projectId: meta?.project_id ?? workers[0].projectId,
          status: meta?.status ?? 'running',
          pending: 0,
          done: false,
          role: 'conductor',
          conductorRunId: null,
          endReason: null,
          stuck: false,
        },
        workers,
      })
    }

    // Sort key: pending first, then done — a conductor folds in its workers'
    // urgency so a conductor with a blocked worker floats to the top.
    const urgency = (t: Top): [number, number] => {
      if (t.kind === 'single') return [t.row.pending > 0 ? 1 : 0, t.row.done ? 1 : 0]
      const pending = t.header.pending + t.workers.reduce((s, w) => s + w.pending, 0)
      return [pending > 0 ? 1 : 0, t.header.done ? 1 : 0]
    }
    tops.sort((a, b) => urgency(b)[0] - urgency(a)[0] || urgency(b)[1] - urgency(a)[1])

    const out: DisplayRow[] = []
    for (const top of tops) {
      if (top.kind === 'single') {
        out.push({ row: top.row, isGroup: false, workerCount: 0 })
        continue
      }
      // Merge the workers' state onto the conductor row so one row conveys the
      // whole group: pending = any worker needs permission; running = the
      // conductor or any worker is still streaming; done = the conductor itself
      // finished and every worker settled; stuck = the conductor or any worker.
      const groupPending = top.header.pending + top.workers.reduce((s, w) => s + w.pending, 0)
      const anyRunning =
        top.header.status === 'running' || top.workers.some((w) => w.status === 'running')
      const merged: DockRow = {
        ...top.header,
        status: anyRunning ? 'running' : top.header.status,
        pending: groupPending,
        done: !anyRunning && groupPending === 0 && top.header.done,
        stuck: top.header.stuck || top.workers.some((w) => w.stuck),
      }
      out.push({ row: merged, isGroup: true, workerCount: top.workers.length })
    }
    return out
  })

  function isFailure(status: string): boolean {
    return status === 'failed' || status === 'cancelled'
  }

  function failureLabel(row: DockRow): string {
    if (row.status !== 'cancelled') return t(limitStopKey(row.endReason) ?? 'misc.activeRuns.failed')
    return row.endReason === QUOTA_END_REASON ? t('misc.activeRuns.stoppedQuota') : t('misc.activeRuns.stopped')
  }

  const activeRunId = computed(() =>
    typeof route.params.runId === 'string' ? route.params.runId : null,
  )

  function label(row: DockRow): string {
    // Read from the session-wide metadata cache, not `runsStore.runs` — that
    // array only holds the foreground project's runs and is replaced on every tab
    // switch, so a background project's active run would otherwise fall back to
    // the project name (the "title changes on tab switch" bug).
    const run = runsStore.runMeta.get(row.runId)
    if (run?.title?.trim()) return run.title.trim()
    if (run && run.run_type !== 'session' && run.ref_number != null) {
      return `${run.run_type === 'analyze_issue' ? 'Issue' : 'PR'} #${run.ref_number}`
    }
    return projectsStore.projects.find((p) => p.id === row.projectId)?.name ?? 'Run'
  }

  function projectName(projectId: string): string {
    return projectsStore.projects.find((p) => p.id === projectId)?.name ?? 'Project'
  }

  async function open(row: DockRow) {
    const to = { name: 'project-run-detail', params: { projectId: row.projectId, runId: row.runId } }
    // Unsaved file edits on screen: ask before anything changes, so Cancel leaves
    // the run unseen and the tab where it was.
    const drop = await confirmLeaveFirst(runsLeftByRoute(router.currentRoute.value, to))
    if (!drop) return
    // Opening the run counts as viewing it — clear its finished notification.
    live.markSeen(row.runId)
    // A conductor row stands in for its workers, so opening it acknowledges their
    // finished notifications too — no need to visit each worker. Pending
    // permissions are left alone; those still need an explicit answer.
    if (row.role === 'conductor') {
      const finishedWorkers: string[] = []
      live.sessions.forEach((s) => {
        if (s.notifyDone && runsStore.runMeta.get(s.runId)?.conductor_run_id === row.runId) {
          finishedWorkers.push(s.runId)
        }
      })
      finishedWorkers.forEach((id) => live.markSeen(id))
    }
    tabsStore.open(row.projectId, row.runId)
    if (row.runId === activeRunId.value) return
    drop()
    router.push(to).catch((err) => logNavError('activeRunRows.open', err))
  }

  return {
    displayRows,
    waitingCount,
    doneCount,
    activeRunId,
    isFailure,
    failureLabel,
    label,
    projectName,
    open,
  }
}
