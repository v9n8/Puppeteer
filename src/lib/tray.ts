// System tray window + session switcher (macOS menu bar, Windows notification
// area, Linux AppIndicator). Per-OS icon and click handling live in Rust.
//
// The tray icon is created in Rust (see src-tauri/src/commands/tray.rs); its menu
// is described here and pushed down via `set_tray_menu`, mirroring how the app
// menu bar works (appMenu.ts). That keeps labels on the app language and lets each
// session pop-out show its own run title.
//
// On top sits a quick action (New Note…), routed to the same handler as the
// app menu's File item.
//
// The menu lists every open window: the main window first, then each pop-out
// (session, file viewer, item editor). Clicking a row focuses that window;
// Rust maps the item id (the window label) back to the window.
//
// Below the windows, the main window adds every running session (streaming or
// awaiting a permission). A conductor with active workers becomes a submenu so a
// big fan-out doesn't stretch the menu. Clicking a session is routed back to the
// main window (`tray://open-run`), which focuses the run's pop-out if it has one
// or shows the run in itself (see `openRunFromTray` callers in App.vue).
//
// The two sections are sent separately and Rust caches each (see tray.rs): any
// window may resend the window list, but only the main window knows every live
// run, so a pop-out's refresh must not touch the session section.
//
// Re-sent whenever the window set changes: on startup, when a session window opens
// or closes, and when a run is renamed (which updates the pop-out's OS title). The
// main window also re-sends whenever the session section's contents change.
import {
  getAllWebviewWindows,
  getCurrentWebviewWindow,
  type WebviewWindow,
} from '@tauri-apps/api/webviewWindow'
import { invoke } from '@/lib/tauri'
import { clip, windowNameFor } from '@/lib/windowNames'
import { i18n } from '@/i18n'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useRunsStore } from '@/stores/runs'
import { useProjectsStore } from '@/stores/projects'
import { useBackgroundProcessesStore } from '@/stores/backgroundProcesses'
import { useSideChatsStore } from '@/stores/sideChats'
import { foldSideChatPending, sideChatMainBySide } from '@/lib/sideChatNotify'
import { TRAY_PROCS_ID, trayCount } from '@/lib/backgroundProcesses'
import { useFeaturesStore } from '@/stores/features'
import { trayQuickActions } from '@/lib/featureGate'
import { pauseTrayItems } from '@/lib/notificationPause'
import { useNotificationPauseStore } from '@/stores/notificationPause'
import { emit } from '@tauri-apps/api/event'
import { forgetWindow, recordWindow } from '@/lib/windowRegistry'
import { WINDOWS_CHANGED, type WindowMeta } from '@/lib/windowsOverlay'
import { logIgnored } from '@/lib/globalErrors'

type TrayItem =
  | { kind: 'item'; id: string; label: string }
  | { kind: 'header'; label: string }
  | { kind: 'submenu'; label: string; items: TrayItem[] }
  | { kind: 'separator' }

/**
 * Keep the menu-bar switcher in sync as a pop-out comes and goes: call this right
 * after `new WebviewWindow(...)` so the window appears in the switcher once it's
 * created and drops out when it's closed. Any window the user can switch to should
 * be tracked (session, file viewer, item editor, …).
 */
export function trackWindowForTray(win: WebviewWindow, meta?: WindowMeta): void {
  // `meta` is what only the opener knows (project, run…): the open-windows overlay reads it.
  recordWindow(win.label, meta)
  const changed = () => void emit(WINDOWS_CHANGED).catch((err) => logIgnored('tray.windowsChanged', err))
  win.once('tauri://created', () => {
    void refreshTray()
    changed()
  })
  win.once('tauri://destroyed', () => {
    forgetWindow(win.label)
    void refreshTray()
    changed()
  })
}

// Menu ids share a `tray:` namespace so the Rust app-menu handler ignores them
// (both handlers see every click — see tray.rs). `tray:win:<label>` focuses a
// window; `tray:run:<runId>` opens a session; `tray:procs` opens the Processes
// screen; `tray:pause:<preset>` pauses notifications (handled in Rust); Quit is
// appended by Rust.
const winId = (label: string) => `tray:win:${label}`
const runId = (id: string) => `tray:run:${id}`
// `tray:menu:<id>` runs app-menu action `<id>` in the main window (see tray.rs).
const menuActionId = (id: string) => `tray:menu:${id}`

/** Emitted by Rust to the main window when a session row is clicked. */
export const TRAY_OPEN_RUN = 'tray://open-run'
export interface TrayOpenRun {
  runId: string
}

function t(key: string, named?: Record<string, unknown>): string {
  return named ? i18n.global.t(key, named) : i18n.global.t(key)
}

// The label shown for a window in the switcher; the naming rules live in
// lib/windowNames.ts so they can be unit-tested.
export function labelFor(windowLabel: string, osTitle: string): string {
  return clip(windowNameFor(windowLabel, osTitle, t))
}

interface ActiveRun {
  runId: string
  projectId: string
  pending: number
}

// Same naming as the Active runs dock: issue/PR runs by number, sessions by title,
// else the project name — read from the session-wide `runMeta` cache so runs of
// background projects are named too. The project is appended for context.
function runLabel(r: ActiveRun): string {
  const { name, project } = runDisplayName(r.runId, r.projectId)
  return clip(project && name !== project ? `${name} — ${project}` : name)
}

/**
 * A run's human-readable name and its project's name (empty if unknown). Shared by
 * the tray and the permission windows so both identify a run the same way.
 */
export function runDisplayName(runId: string, projectId: string): { name: string; project: string } {
  const runs = useRunsStore()
  const project = useProjectsStore().projects.find((p) => p.id === projectId)?.name ?? ''
  const meta = runs.runMeta.get(runId)
  let name = ''
  if (meta?.title?.trim()) {
    name = meta.title.trim()
  } else if (meta && meta.run_type !== 'session' && meta.ref_number != null) {
    name = `${meta.run_type === 'analyze_issue' ? 'Issue' : 'PR'} #${meta.ref_number}`
  } else {
    name = project || t('tray.untitledSession')
  }
  return { name, project }
}

// ⚠ = blocked on a permission / question, ● = streaming.
const mark = (pending: number) => (pending > 0 ? '⚠ ' : '● ')

/**
 * The running-session section, built from the main window's stores (only it sees
 * every live run), then background processes and "Pause notifications". Reads
 * reactive state, so App.vue also uses it as a watch source to resend the menu
 * whenever the section's contents change (a pause starting, ending or expiring too).
 */
export function buildSessionItems(): TrayItem[] {
  return [...buildRunItems(), ...buildProcessItems(), ...buildPauseItems()]
}

// Ungated (no feature switch): pausing never turns a kind of banner on. The store
// keeps `until` on the wall clock, so the menu follows it (reactive, no clock read here).
function buildPauseItems(): TrayItem[] {
  return pauseTrayItems(useNotificationPauseStore().until || null, t)
}

// "Background processes (N)": sessions plus processes left behind, so stray dev
// servers stay reachable from the menu bar. Last in the session section, which
// Rust renders right before Quit; a click comes back as `tray:open-processes`.
function buildProcessItems(): TrayItem[] {
  const n = trayCount(useBackgroundProcessesStore().counts)
  if (n <= 0) return []
  return [
    { kind: 'separator' },
    { kind: 'item', id: TRAY_PROCS_ID, label: t('tray.backgroundProcesses', { count: n }) },
  ]
}

function buildRunItems(): TrayItem[] {
  const live = useLiveRunsStore()
  const runs = useRunsStore()

  const rows: ActiveRun[] = []
  for (const s of live.sessions.values()) {
    const pending = s.permissionQueue.length
    if (s.status === 'running' || pending > 0) {
      rows.push({ runId: s.runId, projectId: s.projectId, pending })
    }
  }
  // Side chats (TU-09) live in their session's panel: their prompts wait on the main session's item.
  const mainBySide = sideChatMainBySide(live.sessions.values(), useSideChatsStore().panels)
  const active = foldSideChatPending(rows, mainBySide, (runId, projectId) => ({ runId, projectId, pending: 0 }))

  const header: TrayItem = {
    kind: 'header',
    label: active.length
      ? t('tray.runningSessions', { count: active.length })
      : t('tray.noRunningSessions'),
  }
  if (!active.length) return [header]

  // Workers are folded into a submenu under the conductor that spawned them.
  const workersByConductor = new Map<string, ActiveRun[]>()
  for (const r of active) {
    const parent = runs.runMeta.get(r.runId)?.conductor_run_id
    if (!parent) continue
    const list = workersByConductor.get(parent) ?? []
    list.push(r)
    workersByConductor.set(parent, list)
  }

  type Top = { pending: number; item: TrayItem }
  const tops: Top[] = []
  const seen = new Set<string>()
  const pushGroup = (conductor: ActiveRun, workers: ActiveRun[]) => {
    const pending = conductor.pending + workers.reduce((n, w) => n + w.pending, 0)
    workers.sort((a, b) => b.pending - a.pending)
    tops.push({
      pending,
      item: {
        kind: 'submenu',
        label: `${mark(pending)}${runLabel(conductor)} (${workers.length})`,
        items: [
          { kind: 'item', id: runId(conductor.runId), label: runLabel(conductor) },
          { kind: 'separator' },
          ...workers.map(
            (w): TrayItem => ({ kind: 'item', id: runId(w.runId), label: `${mark(w.pending)}${runLabel(w)}` }),
          ),
        ],
      },
    })
  }

  for (const r of active) {
    const parent = runs.runMeta.get(r.runId)?.conductor_run_id
    if (parent && workersByConductor.has(parent)) continue
    const workers = workersByConductor.get(r.runId)
    if (workers) {
      pushGroup(r, workers)
      seen.add(r.runId)
    } else {
      tops.push({
        pending: r.pending,
        item: { kind: 'item', id: runId(r.runId), label: `${mark(r.pending)}${runLabel(r)}` },
      })
    }
  }
  // A conductor can finish its own turn while its workers keep running; still
  // group those workers under it rather than letting them vanish.
  for (const [conductorId, workers] of workersByConductor) {
    if (seen.has(conductorId)) continue
    const meta = runs.runMeta.get(conductorId)
    pushGroup({ runId: conductorId, projectId: meta?.project_id ?? workers[0].projectId, pending: 0 }, workers)
  }

  // Runs awaiting the user first; otherwise keep a stable order.
  tops.sort((a, b) => Number(b.pending > 0) - Number(a.pending > 0))
  return [header, ...tops.map((x) => x.item)]
}

// Serialize refreshes: several triggers (open + title-set + destroyed) can fire in
// a burst, and set_tray_menu should apply them in order without overlapping.
let refreshing = false
let queued = false

/** Rebuild the tray menu from the currently open windows and push it to Rust. */
export async function refreshTray(): Promise<void> {
  if (refreshing) {
    queued = true
    return
  }
  refreshing = true
  try {
    const wins = await getAllWebviewWindows()
    const items: TrayItem[] = [{ kind: 'header', label: t('tray.windows') }]
    // Run by the main window (tray.rs) whichever window sent this list.
    items.push({ kind: 'item', id: menuActionId('window.openWindows'), label: t('windows.openWindows') })

    // Main window pinned first; every other Puppeteer window follows, sorted by
    // label so the order stays stable across refreshes rather than following
    // getAllWebviewWindows' arbitrary order.
    if (wins.some((w) => w.label === 'main')) {
      items.push({ kind: 'item', id: winId('main'), label: t('tray.mainWindow') })
    }

    const others = wins
      .filter((w) => w.label !== 'main')
      .sort((a, b) => a.label.localeCompare(b.label))
    for (const w of others) {
      let title = ''
      try {
        title = await w.title()
      } catch {
        /* window may be mid-teardown */
      }
      items.push({ kind: 'item', id: winId(w.label), label: labelFor(w.label, title) })
    }

    // The badge = every running session (including ones never popped out into
    // their own window), so it must come from the main window's store — each
    // pop-out only tracks its own run. Same for the session section. Other
    // windows omit `title` / `sessions` entirely so they can't clobber what the
    // main window set (see tray.rs).
    // Quick capture without bringing up the main window first.
    const features = useFeaturesStore()
    const quick = trayQuickActions(features.tree, features.loaded)

    const spec: {
      actions?: TrayItem[]
      windows: TrayItem[]
      sessions?: TrayItem[]
      quitLabel: string
      title?: string
    } = { windows: items, quitLabel: t('tray.quit') }
    if (quick) {
      spec.actions = quick.map(([action, labelKey]): TrayItem => ({ kind: 'item', id: menuActionId(action), label: t(labelKey) }))
    }
    let isMain = false
    try {
      isMain = getCurrentWebviewWindow().label === 'main'
    } catch {
      /* outside the Tauri shell */
    }
    if (isMain) {
      // Running-session count beside the glyph.
      const running = useLiveRunsStore().runningIds.length
      spec.title = running > 0 ? String(running) : ''
      spec.sessions = buildSessionItems()
    }

    await invoke('set_tray_menu', { spec })
  } catch {
    // Outside the Tauri shell (browser dev) there is no tray.
  } finally {
    refreshing = false
    if (queued) {
      queued = false
      void refreshTray()
    }
  }
}
