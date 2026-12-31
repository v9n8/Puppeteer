import { createRouter, createWebHistory, type RouteLocationNormalized, type RouteRecordRaw } from 'vue-router'
import { emit } from '@tauri-apps/api/event'
import { prInboxTarget } from '../lib/prInboxWindow'
import { calendarTarget } from '../lib/calendarWindow'
import { STATS_PATH, openStatsWindow, statsTarget } from '../lib/statsWindow'
import { statsProjectFromQuery, statsTabFromQuery } from '../lib/statsTab'
import { notesTarget, openNotesWindow } from '../lib/secretNotesWindow'
import { NOTES_PATH } from '../lib/screenRoutes'
import { projectPageQuery } from '../lib/projectSections'
import { NAV_ROUTES } from '../lib/navigation'
import { FALLBACK_PATH, routeFeature } from '../lib/featureGate'
import { useFeaturesStore } from '../stores/features'
import { useWorkspaceTabsStore } from '../stores/workspaceTabs'
import { useProjectsStore } from '../stores/projects'
import { fallbackSessionProject, homePath, sessionNavTarget, sessionPath } from '../lib/sidebarNav'
import { IS_SESSION_WINDOW } from '../lib/windowMode'
import { getOpenMode } from '../lib/windowPlacement'
import { SCREEN_OPEN_ROUTE, screenGuard, type ScreenOpenRoute } from '../lib/detachedScreens'
import { openSettingsWindow } from '../lib/settingsWindow'
import { LEGACY_SECRET_NOTES_PATH, parseNotesQuery, secretNotesRedirect } from '../lib/notesScope'
import { CATCH_ALL_ROUTE } from './catchAll'
import {
  REMOTE_PATH, isLegacyRemoteLink, isSettingsSectionId, mcpLegacyLocation, resolveSettingsPlace, settingsLocation,
  settingsPlaceFromRoute, settingsRedirect,
} from '../lib/settingsSections'
import { logIgnored } from '@/lib/globalErrors'

/**
 * Settings opens where the user keeps it (lib/windowPlacement): here, or its own
 * window, which comes forward on the asked section while this window stays put.
 * A session pop-out never turns into Settings: it hands the link to the main
 * window or the Settings window. `/settings` alone names no section, so an open
 * Settings window keeps its own.
 */
async function settingsGuard(to: RouteLocationNormalized, from: RouteLocationNormalized) {
  // Before any Settings window opens for it: Remote control has a screen of its own now.
  if (isLegacyRemoteLink(to.name === 'settings' ? to.query.section : to.params.section, to.query)) {
    if (!IS_SESSION_WINDOW) return REMOTE_PATH
    emit<ScreenOpenRoute>(SCREEN_OPEN_ROUTE, { path: REMOTE_PATH })
      .catch((e) => console.error('[router] cannot open Remote control from the session window', e))
    return false
  }
  const place = to.name === 'settings'
    ? resolveSettingsPlace(to.query.section)
    : settingsPlaceFromRoute(to.params, to.query)
  const openWindow = () => openSettingsWindow(place)
  if (IS_SESSION_WINDOW) {
    const asked = getOpenMode('settings') === 'window'
      ? openWindow()
      : emit<ScreenOpenRoute>(SCREEN_OPEN_ROUTE, { path: to.fullPath })
    asked.catch((e) => console.error('[router] cannot open Settings from the session window', e))
    return false
  }
  const verdict = await screenGuard({ screen: 'settings', path: '/settings', openWindow })(to, from)
  if (verdict !== true) return verdict
  if (to.name === 'settings') return settingsRedirect(to.query)
  // An old id (`/settings/github`) or an unknown one in the path: its canonical route.
  if (!isSettingsSectionId(to.params.section)) return settingsLocation(place!)
  return true
}

// Servers edit in their list's detail pane now; the old
// editor URLs redirect there so stale links keep working.
function editorRedirects(base: string): RouteRecordRaw[] {
  return [
    { path: `${base}/new`, redirect: { path: base, query: { new: '1' } } },
    { path: `${base}/:id/edit`, redirect: (to) => ({ path: base, query: { id: String(to.params.id) } }) },
  ]
}

// Each view is its own chunk, loaded on first visit: every window starts from
// this entry, and a pop-out or the permission prompt never shows most screens.
const router = createRouter({
  history: createWebHistory(),
  routes: [
    // Start-up lands on the tab used last (the store reads localStorage when created).
    { path: '/', redirect: () => {
      const tabs = useWorkspaceTabsStore()
      return homePath(tabs.tabs, tabs.recent)
    } },
    // Virtual (sidebar Session, Go menu, ⌘K): never rendered or kept in history.
    // The Session of the tab in use, else of the project used last, or the
    // Projects screen asking to add one.
    { path: '/session', redirect: () => {
      const tabs = useWorkspaceTabsStore()
      const params = router.currentRoute.value.params.projectId
      const target = sessionNavTarget(tabs.tabs, tabs.recent, typeof params === 'string' ? params : null)
      if (target) return sessionPath(target)
      const projectId = fallbackSessionProject(tabs.recent, useProjectsStore().projects)
      return projectId ? sessionPath({ projectId, runId: null }) : { path: '/projects', query: { add: '1' } }
    } },
    { path: '/library', name: 'library', component: () => import('../views/LibraryView.vue') },
    // The Library replaced these screens (UX-54); old links, editor URLs included, land on it.
    ...['/skills', '/rules', '/agents', '/commands', '/import'].map((base) => ({
      path: `${base}/:rest(.*)*`,
      redirect: '/library',
    })),
    // MCP became Settings › Connections › MCP (V3-51); old links, editor URLs included, land there.
    { path: '/mcp', redirect: (to) => mcpLegacyLocation(to.query) },
    { path: '/mcp/new', redirect: () => mcpLegacyLocation({ new: '1' }) },
    { path: '/mcp/:id/edit', redirect: (to) => mcpLegacyLocation({}, String(to.params.id)) },
    { path: '/servers', name: 'servers', component: () => import('../views/ServersView.vue') },
    ...editorRedirects('/servers'),
    { path: '/remote', name: 'remote', component: () => import('../views/RemoteView.vue') },
    { path: '/projects', name: 'projects', component: () => import('../views/ProjectsView.vue') },
    { path: '/search', name: 'session-search', component: () => import('../views/SessionSearchView.vue') },
    { path: '/schedules', name: 'schedules', component: () => import('../views/SchedulesView.vue') },
    { path: '/trash', name: 'trash', component: () => import('../views/TrashView.vue') },
    { path: '/health', name: 'config-health', component: () => import('../views/ConfigHealthView.vue') },
    // PR Inbox, Calendar and Notes are screens of the main window or of
    // their own window (the saved choice, the main window by default; lib/windowPlacement).
    // `?project=` / `?id=` carry over to the window when that is where they live.
    {
      path: '/pr-inbox',
      name: 'pr-inbox',
      component: () => import('../views/PrInboxView.vue'),
      beforeEnter: screenGuard(prInboxTarget),
    },
    { path: '/mentions', name: 'github-mentions', component: () => import('../views/GithubMentionsView.vue') },
    {
      path: NOTES_PATH,
      name: 'notes',
      component: () => import('../views/NotesView.vue'),
      beforeEnter: (to, from) => {
        // A session pop-out never hosts Notes (the vault commands refuse it): the main window opens it.
        if (IS_SESSION_WINDOW) {
          emit<ScreenOpenRoute>(SCREEN_OPEN_ROUTE, { path: to.fullPath }).catch((err) => logIgnored('router.screenOpen', err))
          return false
        }
        const features = useFeaturesStore()
        const loc = parseNotesQuery(to.query, {
          notesOn: features.isOn('productivity.notes'),
          vaultOn: features.isOn('productivity.secret_vault'),
        })
        return screenGuard({ ...notesTarget, openWindow: () => openNotesWindow(loc) })(to, from)
      },
    },
    { path: '/projects/:projectId', name: 'project-run', component: () => import('../views/RunView.vue') },
    { path: '/projects/:projectId/run/:runId', name: 'project-run-detail', component: () => import('../views/RunView.vue') },
    // The project settings page became the tabs of the Projects page (UX-50); old links land there.
    {
      path: '/projects/:projectId/settings',
      name: 'project-settings',
      redirect: (to) => ({ path: '/projects', query: projectPageQuery(String(to.params.projectId), to.query.section) }),
    },
    // Stats too: a screen of the main window or of its own window (lib/statsWindow);
    // `?tab=` (e.g. the Storage settings link) and the Sessions tab's `?project=` reach the window as well.
    {
      path: STATS_PATH,
      name: 'stats',
      component: () => import('../views/StatsView.vue'),
      beforeEnter: (to, from) => {
        const tab = statsTabFromQuery(to.query.tab)
        const project = statsProjectFromQuery(to.query.project)
        return screenGuard({ ...statsTarget, openWindow: () => openStatsWindow(tab, project) })(to, from)
      },
    },
    { path: '/calendar', name: 'calendar', component: () => import('../views/CalendarView.vue'), beforeEnter: screenGuard(calendarTarget) },
    // Settings is a screen of the main window or of its own window (settingsGuard).
    // `/settings` and old `/settings?section=` links never render: they land on
    // `/settings/<section>`, so ⌘, and the menu keep working.
    { path: '/settings', name: 'settings', component: () => import('../views/SettingsView.vue'), beforeEnter: settingsGuard },
    { path: '/settings/:section', name: 'settings-section', component: () => import('../views/SettingsView.vue'), beforeEnter: settingsGuard },
    // Secret notes became the Secret scope of Notes (NT-06); old links land there.
    { path: LEGACY_SECRET_NOTES_PATH, redirect: (to) => secretNotesRedirect(to.query) },
    { path: '/running', name: 'running', component: () => import('../views/RunningView.vue') },
    { path: '/board', name: 'board', component: () => import('../views/BoardView.vue') },
    // The Background processes screen became a tab of Running (V3-53).
    { path: '/processes', redirect: { path: '/running', query: { tab: 'processes' } } },
    // Settings › About replaced the About screen; old links land there.
    { path: '/about', redirect: '/settings/about' },
    CATCH_ALL_ROUTE,
  ],
})

// A destination whose feature is off is turned away whichever way it was reached
// (typed URL, deep link, a pop-out asking this window to navigate). Runs before
// the `beforeEnter` diverts above, so those never open a window for it.
router.beforeEach(async (to) => {
  const feature = routeFeature(to.path, NAV_ROUTES)
  if (feature === undefined) return true
  return (await useFeaturesStore().isOnAfterLoad(feature)) ? true : FALLBACK_PATH
})

export default router
