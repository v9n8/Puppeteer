import type { Component } from 'vue'
import {
  AtSign,
  HardDrive,
  FolderOpen,
  GitPullRequest,
  BarChart3,
  CalendarDays,
  Activity,
  Kanban,
  Settings,
  Search,
  CalendarClock,
  Library,
  MessageSquare,
  StickyNote,
  Smartphone,
} from 'lucide-vue-next'
import { NOTES_SCREEN_FEATURE } from '@/lib/featureGate'
import type { DetachableScreen } from '@/lib/windowPlacementCore'
import type { SidebarGroupId } from '@/lib/sidebarNav'

/**
 * The app's top-level destinations. Shared by the sidebar, the native "Go" menu
 * and ⌘K so they can never drift — adding a screen in one place adds it to all.
 *
 * `group` is the sidebar group (lib/sidebarNav owns the order inside it); the Go
 * menu draws a divider wherever it changes, so keep a group's routes together
 * here.
 */
export type NavGroup = SidebarGroupId

export interface NavRoute {
  path: string
  /** i18n key under the `nav` namespace. */
  labelKey: string
  icon: Component
  group: NavGroup
  /**
   * Module or prop id (lib/featureGate) the destination belongs to: while it is
   * off, the sidebar and Go menu drop the entry and the router turns the path away.
   */
  feature?: string
  /** i18n key of the ⌘K row when it reads differently from the sidebar label. */
  paletteLabelKey?: string
  /** False keeps it out of the sidebar; the Go menu and ⌘K still list it. */
  sidebar?: false
  /** The screen whose saved open mode (lib/windowPlacement) marks the entry with ↗. */
  screen?: DetachableScreen
  /**
   * Unfinished screen: the sidebar row shows the Beta badge (⌘K and the Go menu do not). The
   * screen's header places `<BetaBadge />` itself, so change both together.
   */
  beta?: true
}

export const NAV_ROUTES: NavRoute[] = [
  // Virtual: the router sends it to the Session of the tab in use (or asks to add a Project).
  { path: '/session', labelKey: 'nav.session', icon: MessageSquare, group: 'work' },
  { path: '/board', labelKey: 'nav.board', icon: Kanban, group: 'work', feature: 'sessions.board', paletteLabelKey: 'board.nav' },
  { path: '/projects', labelKey: 'nav.projects', icon: FolderOpen, group: 'work' },
  { path: '/running', labelKey: 'nav.running', icon: Activity, group: 'work' },
  { path: '/schedules', labelKey: 'nav.schedules', icon: CalendarClock, group: 'work', feature: 'orchestration.schedules', beta: true },
  { path: '/search', labelKey: 'nav.search', icon: Search, group: 'work', sidebar: false, feature: 'sessions.cross_session_search' },
  // The router's screen guard sends a screen to its own window when that is where the user keeps it.
  { path: '/notes', labelKey: 'item.navNotes', icon: StickyNote, group: 'mine', feature: NOTES_SCREEN_FEATURE, screen: 'notes' },
  { path: '/calendar', labelKey: 'nav.calendar', icon: CalendarDays, group: 'mine', feature: 'productivity.calendar', screen: 'calendar', beta: true },
  { path: '/pr-inbox', labelKey: 'nav.prInbox', icon: GitPullRequest, group: 'mine', feature: 'code_hosting.pr_inbox', screen: 'pr-inbox' },
  { path: '/mentions', labelKey: 'nav.githubMentions', icon: AtSign, group: 'mine', feature: 'code_hosting.mentions' },
  { path: '/library', labelKey: 'nav.library', icon: Library, group: 'agent' },
  { path: '/servers', labelKey: 'nav.servers', icon: HardDrive, group: 'agent', feature: 'infra_access.vps', beta: true },
  // Drives Sessions from a phone through a relay the user hosts (lib/remoteIndicator REMOTE_FEATURE).
  { path: '/remote', labelKey: 'nav.remote', icon: Smartphone, group: 'agent', feature: 'remote.remote_control', beta: true },
  { path: '/stats', labelKey: 'nav.stats', icon: BarChart3, group: 'foot', feature: 'usage.stats', screen: 'stats' },
  { path: '/settings', labelKey: 'nav.settings', icon: Settings, group: 'foot', screen: 'settings' },
]
