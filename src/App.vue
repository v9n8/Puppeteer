<script setup lang="ts">
import { computed, onMounted, onBeforeUnmount, ref, watch } from 'vue'
import { RouterView, useRoute, useRouter } from 'vue-router'
import { type UnlistenFn } from '@tauri-apps/api/event'
import { useProjectsStore } from '@/stores/projects'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useModelCatalogStore } from '@/stores/modelCatalog'
import { useWorkspaceTabsStore } from '@/stores/workspaceTabs'
import { useUILayoutStore } from '@/stores/uiLayout'
import { useFeaturesStore } from '@/stores/features'
import { useI18n } from 'vue-i18n'
import { setLocale } from '@/i18n'
import PermissionNotifier from '@/components/PermissionNotifier.vue'
import InterruptedRunsBanner from '@/components/InterruptedRunsBanner.vue'
import PermissionWindowManager from '@/components/PermissionWindowManager.vue'
import CalendarReminder from '@/components/CalendarReminder.vue'
import NoteReminder from '@/components/NoteReminder.vue'
import UpdateDialog from '@/components/UpdateDialog.vue'
import WhatsNewToast from '@/components/WhatsNewToast.vue'
import CommandPalette from '@/components/CommandPalette.vue'
import { useProjectSwitcher } from '@/composables/useProjectSwitcher'
import { ConfirmModal, PromptModal, ToastHost } from '@/components/ui'
// Not in the ui index: the phone controller imports that index and has no impact dialog.
import ImpactConfirmDialog from '@/components/ui/ImpactConfirmDialog.vue'
import ConfigHealthPopup from '@/components/configHealth/ConfigHealthPopup.vue'
import { useConfigHealthStore } from '@/stores/configHealth'
import ImageCompareHost from '@/components/ImageCompareHost.vue'
import SelectionToolbar from '@/components/SelectionToolbar.vue'
import AppPopoutHost from '@/components/app/AppPopoutHost.vue'
import ErrorBoundary from '@/components/ErrorBoundary.vue'
import AppTitlebar from '@/components/app/AppTitlebar.vue'
import AgentStatusStrip from '@/components/app/AgentStatusStrip.vue'
import AppSidebar from '@/components/app/AppSidebar.vue'
import { openSlackWindow } from '@/lib/slackWindow'
import { logIgnored } from '@/lib/globalErrors'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useRouteCaptureContext } from '@/composables/useRouteCaptureContext'
import { useMainWindowEvents } from '@/composables/useMainWindowEvents'
import { useRoutingNotice } from '@/composables/useRoutingNotice'
import { useAutoDoneToast } from '@/composables/useAutoDoneToast'
import { useImpactAppliedToast } from '@/composables/useImpactAppliedToast'
import { useDefaultAccountToast } from '@/composables/useDefaultAccountToast'
import { useProjectDefaultsRepairedToast } from '@/composables/useProjectDefaultsRepairedToast'
import { useDataRootNotice } from '@/composables/useDataRootNotice'
import { useVaultOpenGuard } from '@/composables/useVaultOpenGuard'
import { useFindShortcut } from '@/composables/usePageFind'
import { normalizeColorTheme } from '@/lib/colorThemes'
import { applyThemeMode } from '@/lib/themeMode'
import { openItemCreateWindow } from '@/lib/itemWindow'
import { openNotes } from '@/lib/secretNotesWindow'
import {
  ABOUT_ACTION, IS_MAC, applyAppMenu, hasNativeMenu, isMenuActionBound, listenMenuActions, menuAccelerator,
  registerMenuAction, runMenuAction,
} from '@/lib/appMenu'
import {
  NEW_SESSION_ACTION, OPEN_WINDOWS_ACTION, PREVIOUS_PROJECT_ACTION, matchesAccelerator,
} from '@/lib/keymap'
import { openPath, openUrl } from '@tauri-apps/plugin-opener'
import { invoke } from '@/lib/tauri'
import { NAV_ROUTES } from '@/lib/navigation'
import { fallbackPath } from '@/lib/featureGate'
import { REMINDER_LEAD_SETTING, shouldRunReminders } from '@/lib/noteReminders'
import {
  IS_POPOUT_WINDOW,
  IS_SECRET_NOTES_WINDOW,
  IS_SESSION_WINDOW,
  SESSION_WINDOW_PROJECT_ID,
  SESSION_WINDOW_RUN_ID,
  IS_AGENTS_WINDOW,
  IS_SIDE_CHAT_WINDOW,
} from '@/lib/windowMode'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { useRunsStore } from '@/stores/runs'
import { refreshTray, buildSessionItems } from '@/lib/tray'
import { openOverlayOnFocusedWindow } from '@/lib/openWindowsActions'
import { useWindowRunStatus } from '@/composables/useWindowRunStatus'
import { useUnseenBadge } from '@/composables/useUnseenBadge'
import WindowsOverlay from '@/components/windows/WindowsOverlay.vue'
import { useBackgroundProcessesStore } from '@/stores/backgroundProcesses'
import { useNotificationPauseStore } from '@/stores/notificationPause'
import OrphanProcessesPrompt from '@/components/processes/OrphanProcessesPrompt.vue'
import QuitProcessesDialog from '@/components/processes/QuitProcessesDialog.vue'

// Pop-out windows (flags read once in lib/windowMode) render a bare,
// chrome-less host (no sidebar / nav / background work): AppPopoutHost.
// A session pop-out is different from the bare pop-outs above: it reuses the full
// RunView (routed to one run) with the app chrome hidden, so it still needs the
// stores + router — only the sidebar / nav / docks / app-wide notifiers are cut.
// Captured at module load (see windowMode) so it survives the router rewriting
// the URL out from under us on the first navigation.
const isSessionWindow = IS_SESSION_WINDOW
// All pop-out kinds only need the theme applied; skip the main app's data work.
const isPopoutWindow = IS_POPOUT_WINDOW

const route = useRoute()
const router = useRouter()
const { vaultOpenHere } = useVaultOpenGuard()
const projectsStore = useProjectsStore()
const appSettings = useAppSettingsStore()
const tabsStore = useWorkspaceTabsStore()
const uiLayout = useUILayoutStore()
const live = useLiveRunsStore()
const runsStore = useRunsStore()
const bgProcs = useBackgroundProcessesStore()
const features = useFeaturesStore()
// Off is a reminder lead chosen in the Notes header; nothing is scheduled before the settings are read,
// or a stored Off would fire as the default lead while they load.
const noteRemindersOn = computed(() =>
  shouldRunReminders(appSettings.loaded, appSettings.settings?.[REMINDER_LEAD_SETTING]),
)
const { toastError } = useFeatureErrorToast()
const { t, locale } = useI18n()

// Session pop-out: drive the router to the run as early as possible (in setup,
// before first paint) so the window lands on RunView instead of flashing the
// default `/projects` redirect on the way there.
if (isSessionWindow && SESSION_WINDOW_PROJECT_ID && SESSION_WINDOW_RUN_ID) {
  router
    .replace({
      name: 'project-run-detail',
      params: { projectId: SESSION_WINDOW_PROJECT_ID, runId: SESSION_WINDOW_RUN_ID },
    })
    .catch(() => {})
}

// Session pop-out: keep the OS window title on the run's name so the menu-bar
// switcher (lib/tray.ts) can label this window, and refresh the tray whenever the
// title lands or is renamed.
if (isSessionWindow && SESSION_WINDOW_RUN_ID) {
  const runId = SESSION_WINDOW_RUN_ID
  watch(
    () =>
      runsStore.runMeta.get(runId)?.title ??
      runsStore.runs.find((r) => r.id === runId)?.title ??
      null,
    async (title) => {
      const name = (title && title.trim()) || t('tray.untitledSession')
      try {
        const title = IS_SIDE_CHAT_WINDOW ? t('run.sideChat.windowTitle', { name }) : IS_AGENTS_WINDOW ? t('agents.windowTitle', { name }) : name
        await getCurrentWebviewWindow().setTitle(title)
      } catch {
        /* outside the Tauri shell */
      }
      void refreshTray()
    },
    { immediate: true },
  )
}

// Main window owns the menu-bar badge (the running-session count) and the tray's
// running-session section. Refresh the tray whenever either changes — sessions
// starting / finishing / blocking on a permission, or being renamed — even for
// runs that were never popped out into their own window. Debounced: a burst of
// stream events shouldn't rebuild the native menu on every one.
if (!isPopoutWindow && !isSessionWindow) {
  useWindowRunStatus()
  useUnseenBadge()
  useNotificationPauseStore().start()
  let trayTimer: ReturnType<typeof setTimeout> | null = null
  watch(
    () => `${live.runningIds.length}|${JSON.stringify(buildSessionItems())}`,
    () => {
      if (trayTimer) clearTimeout(trayTimer)
      trayTimer = setTimeout(() => {
        trayTimer = null
        void refreshTray()
      }, 150)
    },
  )
}

// A session (or a run-list row) whose `run:done` was missed would stay "running"
// forever and keep the badge lit; poll the backend's live runs while any claims
// to run. Session windows too: they attach no listener for a run they did not
// start (permission prompts are the main window's), so after a reload this is
// what moves their run off 'running'.
if (!isPopoutWindow) {
  let reconcileTimer: ReturnType<typeof setInterval> | null = null
  watch(
    () => live.runningIds.length > 0 || runsStore.runs.some((r) => r.status === 'running'),
    (anyRunning) => {
      if (anyRunning && !reconcileTimer) {
        reconcileTimer = setInterval(() => void live.reconcileRunning(), 10_000)
      } else if (!anyRunning && reconcileTimer) {
        clearInterval(reconcileTimer)
        reconcileTimer = null
      }
    },
    { immediate: true },
  )
}

// Tray rows and pop-outs asking the main window to open a run / a screen / a
// new session (attached in onMounted, main window only).
const { listenMainWindowEvents } = useMainWindowEvents()
const startRoutingNotice = useRoutingNotice()
const startAutoDoneToast = useAutoDoneToast()
const startImpactAppliedToast = useImpactAppliedToast()
const startDefaultAccountToast = useDefaultAccountToast()
const startProjectDefaultsToast = useProjectDefaultsRepairedToast()
const startDataRootNotice = useDataRootNotice()

// The page on screen whose feature was just switched off (Settings, another
// window) moves away, as the router guard would on entry.
watch(
  () => features.tree,
  (tree) => {
    const to = features.loaded && !isPopoutWindow ? fallbackPath(route.path, NAV_ROUTES, tree) : null
    if (to) void router.replace(to)
  },
)

const isRunRoute = computed(
  () => route.name === 'project-run' || route.name === 'project-run-detail',
)

// Force a clean RunView remount only when the *project* changes (heavy stream
// state survives in the liveRuns store); switching runs within a project is
// handled in-place by RunView's own activeRunId watcher. Non-run routes keep a
// stable per-view key so their existing reuse behaviour is unchanged.
const routeKey = computed(() =>
  isRunRoute.value ? `run-${route.params.projectId}` : String(route.name ?? route.path),
)

// Views kept alive across navigation, so returning to one is instant: no
// teardown, no setup() re-run, no DOM rebuild, and scroll position + form state
// survive. Each still refreshes its data on re-entry via `useActivatedRefresh`.
//
// Matched by COMPONENT NAME, which is why every view listed here declares
// `defineOptions({ name })` rather than relying on the name Vue infers from the
// filename.
//
// RunView is deliberately absent: its heavy stream state already lives in the
// liveRuns store (so it survives navigation anyway) and `routeKey` exists
// precisely to force it to remount when the project changes. Do not add it.
//
// Only views with no timers, no event listeners and no cleanup hooks are listed.
// Anything with a lifecycle side effect needs its `onMounted`/`onUnmounted` work
// moved to `onActivated`/`onDeactivated` first — under KeepAlive those hooks no
// longer fire on navigation, so a timer would otherwise run forever in the
// background.
const CACHED_VIEWS = [
  'ServersView',
  'SessionSearchView',
]

// Pin every project the user opens as a workspace tab; remember the run being
// viewed so re-selecting the tab returns to it. Any project screen (settings
// too) makes it the most recently used one, for the switcher and ⌥⌘`.
watch(
  () => [route.name, route.params.projectId, route.params.runId] as const,
  ([name, projectId, runId]) => {
    // A session pop-out is locked to one run; it must not pin workspace tabs.
    if (isSessionWindow) return
    if (typeof projectId === 'string') tabsStore.touch(projectId)
    if ((name === 'project-run' || name === 'project-run-detail') && typeof projectId === 'string') {
      tabsStore.open(projectId, typeof runId === 'string' ? runId : null)
    }
  },
  { immediate: true },
)

// True when the event target is a text-entry surface where Backspace/navigation
// keys are legitimately used to edit text.
function isEditableTarget(el: EventTarget | null): boolean {
  const node = el as HTMLElement | null
  if (!node || typeof node.closest !== 'function') return false
  if (node.isContentEditable) return true
  return !!node.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]')
}

// Swallow navigation keys (mainly Backspace) when focus is NOT in a text field.
// Vietnamese IMEs (Telex/VNI) compose diacritics by injecting Backspace at the
// OS level; if the composer hasn't been focused yet, those Backspaces reach the
// webview and trigger history "back" navigation — the app appears to jump to a
// different screen while the user is just typing. Blocking them here is the
// backstop; RunView still focuses the composer on session open.
function onGlobalNavKeyGuard(e: KeyboardEvent) {
  if (e.key === 'Backspace' && !isEditableTarget(e.target)) {
    e.preventDefault()
  }
}

// Without the native menu (browser dev) its accelerators never fire, so the
// switcher's shortcuts are matched here instead — as CommandPalette does for ⌘K.
const SWITCHER_ACTIONS = [NEW_SESSION_ACTION, PREVIOUS_PROJECT_ACTION, 'file.openProject']
function onSwitcherShortcut(e: KeyboardEvent) {
  if (hasNativeMenu() || e.defaultPrevented || e.isComposing) return
  const id = SWITCHER_ACTIONS.find((a) => {
    const accel = menuAccelerator(a)
    return !!accel && matchesAccelerator(e, accel, IS_MAC)
  })
  if (!id) return
  e.preventDefault()
  runMenuAction(id)
}

// ⌘F opens the find bar of the area being read, in every window but the vault.
// Not in the keymap: a menu accelerator only reaches the main window, so ⌘F is
// one of the keys lib/keymap.ts refuses to give an action.
useFindShortcut()

// ── Native menu bar ─────────────────────────────────────────────────────────
// Every menu action that isn't screen-specific is bound here, at the app root,
// so it works from any route. New Session is bound here too, for the project on
// screen or the last one used; RunView binds it again on top while open, so
// there it keeps the composer's engine choice.
const switcher = useProjectSwitcher()
const routeCaptureContext = useRouteCaptureContext()

/** Open the titlebar switcher. */
function openSwitcher() {
  switcher.open.value = true
}

function bindGlobalMenuActions() {
  const unbinds = [
    registerMenuAction(NEW_SESSION_ACTION, () => switcher.newSessionAnywhere(), { fallback: true }),
    registerMenuAction('file.openProject', () => openSwitcher()),
    registerMenuAction(PREVIOUS_PROJECT_ACTION, () => switcher.goToPreviousProject()),
    // A NEW note is ALWAYS captured in the standalone capture window, from
    // every entry point — menu, shortcut, run screen (existing ones are
    // read and edited on the Notes screen).
    registerMenuAction('file.newNote', () =>
      openItemCreateWindow(routeCaptureContext()),
    ),
    registerMenuAction('window.noteList', () =>
      openNotes(router, { projectId: routeCaptureContext().projectId }),
    ),
    // Secret notes is the Secret scope of the Notes screen.
    registerMenuAction('window.secretNotes', () =>
      openNotes(router, { scope: 'secret', projectId: routeCaptureContext().projectId }),
    ),
    registerMenuAction('window.slackThreads', () =>
      openSlackWindow({ projectId: routeCaptureContext().projectId }),
    ),
    registerMenuAction(OPEN_WINDOWS_ACTION, () => void openOverlayOnFocusedWindow()),
    registerMenuAction(ABOUT_ACTION, () => void router.push('/settings/about').catch(() => {})),
    registerMenuAction('view.toggleSidebar', () => uiLayout.toggleSidebar()),
    // Windows/Linux only — macOS uses the OS full-screen item (see appMenu.ts).
    registerMenuAction('view.toggleFullscreen', async () => {
      const win = getCurrentWebviewWindow()
      await win.setFullscreen(!(await win.isFullscreen())).catch((err) => logIgnored('view.toggleFullscreen', err))
    }),
    registerMenuAction('help.docs', () => openLink(DOCS_URL, 'help.docs')),
    registerMenuAction('help.reportIssue', () => openLink(NEW_ISSUE_URL, 'help.reportIssue')),
    registerMenuAction('help.openLogs', async () => {
      try {
        // Same folder lib.rs points the tracing file appender at (the data
        // root's, so the backend names it).
        const dir = await invoke<string>('app_log_dir')
        await openPath(dir)
      } catch (e) {
        toastError(e, { summary: t('menu.openLogsFailed') })
      }
    }),
    registerMenuAction('help.reload', () => window.location.reload()),
    ...NAV_ROUTES.map((r) =>
      registerMenuAction(`go.${r.path}`, () => router.push(r.path)),
    ),
  ]
  return () => unbinds.forEach((off) => off())
}

const DOCS_URL = 'https://github.com/v9n8/Puppeteer#readme'
const NEW_ISSUE_URL = 'https://github.com/v9n8/Puppeteer/issues/new'

function openLink(url: string, context: string): void {
  openUrl(url).catch((err) => {
    logIgnored(context, err)
    toastError(err, { summary: t('common.openLinkFailed') })
  })
}

let unbindMenuActions: (() => void) | null = null
let unlistenMenu: UnlistenFn | null = null

// Labels carry both the language AND the current layout state ("Hide" vs "Show
// Sidebar"), New Session is greyed out unless a project screen is mounted, and
// the items carry the keymap's shortcuts, so the menu is rebuilt whenever any of
// those moves. Watching the i18n
// locale rather than the settings row avoids rebuilding with stale labels: the
// setting is what *drives* the switch, `locale` is what has actually applied.
watch(
  () =>
    [
      locale.value,
      uiLayout.sidebarMode,
      isMenuActionBound('file.newSession'),
      features.tree,
      appSettings.settings?.keymap_config,
    ] as const,
  () => {
    if (isPopoutWindow || isSessionWindow) return
    applyAppMenu({ sidebarMode: uiLayout.sidebarMode })
  },
)

// Rebuild the tray on language change so its static labels (Main Window / Quit)
// follow the app language, matching the app menu above; and on a feature switch,
// which adds or drops its quick actions.
watch([locale, () => features.tree], () => {
  if (isSessionWindow) return
  void refreshTray()
})

onBeforeUnmount(() => {
  unbindMenuActions?.()
  unbindMenuActions = null
  unlistenMenu?.()
  unlistenMenu = null
  window.removeEventListener('keydown', onGlobalNavKeyGuard, true)
  window.removeEventListener('keydown', onSwitcherShortcut)
})

onMounted(() => {
  window.addEventListener('keydown', onGlobalNavKeyGuard, true)
  window.addEventListener('keydown', onSwitcherShortcut)
})

const isDark = ref(false)

let stopThemeListener = () => {}

function applyTheme(theme: string) {
  stopThemeListener()
  stopThemeListener = applyThemeMode(
    theme,
    document.documentElement,
    window.matchMedia('(prefers-color-scheme: dark)'),
    (dark) => (isDark.value = dark),
  )
}

// Named color palette. Sets the `data-theme` attribute on <html> (see main.css);
// the default (indigo) theme uses no attribute so it falls back to :root/.dark.
function applyColorTheme(theme: string) {
  const t = normalizeColorTheme(theme)
  if (t !== 'default') document.documentElement.setAttribute('data-theme', t)
  else document.documentElement.removeAttribute('data-theme')
}

onMounted(async () => {
  // Every window kind, pop-outs included: each gates its own entries and must
  // follow a switch flipped elsewhere.
  void features.start()
  if (isPopoutWindow) {
    // Pop-out window: only theme matters; skip the main app's data fetches.
    try {
      await appSettings.refresh()
      applyTheme(appSettings.settings?.theme ?? 'system')
      applyColorTheme(appSettings.settings?.color_theme ?? 'default')
      setLocale(appSettings.settings?.language ?? 'en')
    } catch {
      applyTheme('system')
    }
    return
  }
  if (isSessionWindow) {
    // Chrome-less run window: apply the theme, then let RunView (already routed to
    // the run in setup) fetch its own projects / runs and open its stream. Skip
    // the main window's app-wide services — native menu, the
    // run:activated mirror and PermissionNotifier — so a popped-out session can't
    // double-fire OS notifications the main window already owns.
    try {
      await appSettings.refresh()
      applyTheme(appSettings.settings?.theme ?? 'system')
      applyColorTheme(appSettings.settings?.color_theme ?? 'default')
      setLocale(appSettings.settings?.language ?? 'en')
    } catch {
      applyTheme('system')
    }
    return
  }
  // Tracked background processes: counts for the sidebar row + tray, and the
  // first snapshot the startup orphan prompt waits on.
  void bgProcs.start()

  // Native menu bar: bind the actions first, then install the menu, so an
  // impatient click on a freshly drawn item can't land on nothing.
  unbindMenuActions = bindGlobalMenuActions()
  try {
    unlistenMenu = await listenMenuActions()
  } catch {
    // Ignore (e.g. running outside the Tauri shell during dev in a browser).
  }
  applyAppMenu({ sidebarMode: uiLayout.sidebarMode })

  // Populate the menu-bar window switcher (just the main window at first; session
  // pop-outs re-send as they open — see lib/tray.ts / lib/sessionWindow.ts).
  void refreshTray()

  await listenMainWindowEvents()
  // An automatic routing policy version made while the app was closed or starting.
  void startRoutingNotice()
  // Runs auto-set Done after a PR Inbox check (one toast with Undo).
  void startAutoDoneToast()
  // Records changed by an operation from the phone / MCP (one toast with View).
  void startImpactAppliedToast()
  // A deleted default account handed over to another one (or to none).
  void startDefaultAccountToast()
  // Project default models a catalog scan cleared (one toast per engine).
  void startProjectDefaultsToast()
  // An older data folder still beside the home root (shown once).
  void startDataRootNotice()
  // Config health: listen, then one automatic scan (the startup one may have emitted already).
  void useConfigHealthStore().start()

  // Load projects up front so app-wide UI (e.g. permission notifications) can
  // resolve project names without waiting for the Projects view to open.
  projectsStore.fetchProjects()
  projectsStore.fetchConflicts()
  projectsStore.fetchRuleConflicts()
  // Asks the host to scan each newly usable model source; account events and focus follow.
  useModelCatalogStore().ensureLoaded().catch((e) => console.warn('[app] model catalog load failed', e))
  try {
    await appSettings.refresh()
    applyTheme(appSettings.settings?.theme ?? 'system')
    applyColorTheme(appSettings.settings?.color_theme ?? 'default')
    setLocale(appSettings.settings?.language ?? 'en')
  } catch {
    applyTheme('system')
  }
})
</script>

<template>
  <!-- Every pop-out kind and the session pop-out (a gated pop-out whose
       feature is off is always one of the pop-outs, so it lands here too). -->
  <AppPopoutHost v-if="isPopoutWindow || isSessionWindow" />

  <div v-else class="app-shell flex flex-col h-screen bg-background text-foreground overflow-hidden">
    <!-- Unified title bar: brand + open-project tabs + global actions on ONE 40px
         row spanning the whole window, above both columns.

         This is the app's only chrome row. The sidebar has no brand header of
         its own any more, so nothing competes with a view's header for the top
         line, and the run screen gains back ~52px of height for the conversation. -->
    <AppTitlebar />
    <AgentStatusStrip />

    <div class="flex flex-1 min-h-0">
    <!-- Sidebar. The title-bar toggle swaps it between the full column and a
         52px icon rail (all routes, persisted). Only focus mode hides it, and
         only while in the run workspace, so other routes like project settings
         keep their navigation. -->
    <AppSidebar :mode="uiLayout.sidebarMode" />

    <!-- Main content -->
    <main class="flex-1 min-w-0 flex flex-col overflow-hidden">
      <div class="flex-1 min-w-0 overflow-auto">
        <!-- `:key` stays on the inner <component>, NOT on <RouterView>: KeepAlive
             caches entries by their vnode key, and a key on the RouterView would
             tear the whole cache down on every navigation — the opposite of the
             point. `routeKey` keeps its existing contract either way (see above):
             run routes get `run-<projectId>` so RunView still remounts per
             project, other routes get a stable per-view key.
             The error boundary sits OUTSIDE KeepAlive: between KeepAlive and the
             view it would become the cached child and caching would stop. -->
        <RouterView v-slot="{ Component }">
          <ErrorBoundary name="main" :reset-key="route.fullPath">
            <KeepAlive :include="CACHED_VIEWS" :max="8">
              <component :is="Component" :key="routeKey" />
            </KeepAlive>
          </ErrorBoundary>
        </RouterView>
      </div>
    </main>
    </div>

    <!-- Headless: fires native OS notifications for runs awaiting input while the
         app is backgrounded; the in-app signal is the History attention icon. -->
    <PermissionNotifier />

    <!-- Sessions cut off when the app last closed: resume / choose / dismiss.
         Only a click resumes one. -->
    <InterruptedRunsBanner />

    <!-- Headless: opens one standalone permission window per run that is asking
         (viewed, popped-out, or background) and owns the resolve logic. -->
    <PermissionWindowManager />

    <!-- Headless: fires native reminders for upcoming calendar events app-wide;
         clicking opens the event's detail drawer on the Calendar screen.
         Unmounted (timers cleared) while the Calendar or Google is off. -->
    <CalendarReminder v-if="features.isOn('productivity.calendar') && features.isOn('integrations.google')" />
    <!-- Headless: note deadline reminders; here only, so a detached Notes window never doubles one.
         Unmounted (timers cleared) while Notes is off or the reminder lead is Off. -->
    <NoteReminder v-if="features.isOn('productivity.notes') && noteRemindersOn" />

    <!-- Offers a newer release of THIS app, in the main window only. -->
    <UpdateDialog v-if="features.isOn('app.auto_update')" />

    <!-- Notes of THIS app's new version, once. -->
    <WhatsNewToast v-if="features.isOn('app.whats_new')" />

    <!-- ⌘K / Ctrl+K. Main window only: pop-outs (the Secret vault among them)
         and session windows have none. -->
    <CommandPalette v-if="features.isOn('app.command_palette')" />

    <!-- "Open windows" (⌘⇧E): under the title bar, so its button stays in sight. -->
    <WindowsOverlay :top-offset="40" />

    <!-- Startup prompt for processes left running by the previous app session -->
    <OrphanProcessesPrompt />

    <!-- Answers the backend's quit prompt when background processes are running -->
    <QuitProcessesDialog />

    <!-- App-wide confirm dialog host (see useConfirm) -->
    <ConfirmModal />

    <!-- App-wide impact-confirm dialog host (see useImpactConfirm) -->
    <ImpactConfirmDialog />

    <!-- New config health errors (see stores/configHealth) -->
    <ConfigHealthPopup />

    <!-- App-wide text-input dialog host (see usePrompt) -->
    <PromptModal />

    <!-- App-wide toast host (see useToast) -->
    <ToastHost />

    <!-- App-wide side-by-side image comparison (banner + picker + compare view) -->
    <ImageCompareHost />
  </div>

  <!-- The window's one selection toolbar, for whichever screen declared a
       selection surface. Never in the Secret vault window, nor while the vault is
       open in this one: its text must not reach Translate or the clipboard shortcuts. -->
  <SelectionToolbar v-if="!IS_SECRET_NOTES_WINDOW && !vaultOpenHere" />
</template>
