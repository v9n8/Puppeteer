// Everything the command palette can run, as items of lib/commandPalette.
// Shared by the palette and Settings → Command palette (which only needs the
// labels of pinned / hidden ids). Menu-backed items run through the app menu's
// own handlers (lib/appMenu `runMenuAction`), so they behave exactly like the
// menu item and its feature gate.
import { computed, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import {
  AppWindow, BellDot, FolderOpen, LockKeyhole, MessageSquare, Plus, StickyNote, Trash2,
} from 'lucide-vue-next'
import { NAV_ROUTES } from '@/lib/navigation'
import { MENU_ACTION_FEATURES } from '@/lib/featureGate'
import { isMenuActionBound, runMenuAction } from '@/lib/appMenu'
import { OPEN_WINDOWS_ACTION } from '@/lib/keymap'
import { SETTINGS_SECTIONS, groupLabelKey } from '@/lib/settingsSections'
import { paletteTarget, type PaletteItem } from '@/lib/commandPalette'
import { logNavError } from '@/lib/globalErrors'
import { useFeaturesStore } from '@/stores/features'
import { useProjectsStore } from '@/stores/projects'
import { runActivityAt, useRunsStore } from '@/stores/runs'
import { useNextUnread } from '@/composables/useNextUnread'
import { useOpenFeatures } from '@/composables/useOpenFeatures'
import { useToast } from '@/composables/useToast'

export interface PaletteCommand extends PaletteItem {
  icon: Component
  /** A small chip after the label (an archived session's "Archived", an off screen's "Off"). */
  badge?: string
  /** Its feature is off: Enter opens the switch, so its keyboard shortcut (dead while off) is not shown. */
  off?: boolean
  run: () => unknown
}

// Windows of the native Window menu, by action id.
const WINDOW_ACTIONS: readonly { id: string; labelKey: string; icon: Component }[] = [
  { id: 'window.noteList', labelKey: 'menu.noteList', icon: StickyNote },
  { id: 'window.secretNotes', labelKey: 'menu.secretNotes', icon: LockKeyhole },
  { id: OPEN_WINDOWS_ACTION, labelKey: 'windows.openWindows', icon: AppWindow },
]

// Sessions loaded this app session (every project opened so far), newest first.
const MAX_SESSIONS = 30

export function usePaletteItems() {
  const { t } = useI18n()
  const router = useRouter()
  const projects = useProjectsStore()
  const runs = useRunsStore()
  const features = useFeaturesStore()
  const openFeatures = useOpenFeatures()
  const { toast } = useToast()
  const { openSession, nextUnread } = useNextUnread()

  // UX-107: the session unread the longest, in any project; opening it reads it,
  // so the next call goes on to the one after.
  function openNextUnread() {
    const next = nextUnread()
    if (!next) {
      toast.info(t('palette.noUnread'))
      return
    }
    void openSession(next.id, next.projectId)
  }

  const items = computed<PaletteCommand[]>(() => {
    const projectName = new Map(projects.projects.map((p) => [p.id, p.name]))

    const nav: PaletteCommand[] = [
      ...NAV_ROUTES.map((r) => ({
        id: `go.${r.path}`,
        group: 'nav' as const,
        label: t(r.paletteLabelKey ?? r.labelKey),
        icon: r.icon,
        feature: r.feature,
        run: () => runMenuAction(`go.${r.path}`),
      })),
      ...WINDOW_ACTIONS.map((w) => ({
        id: w.id,
        group: 'nav' as const,
        label: t(w.labelKey),
        icon: w.icon,
        feature: MENU_ACTION_FEATURES[w.id],
        run: () => runMenuAction(w.id),
      })),
      // The Trash sits in the sidebar footer, not in NAV_ROUTES (nor the Go menu).
      { id: 'go./trash', group: 'nav', label: t('nav.trash'), icon: Trash2, run: () => router.push('/trash').catch((err) => logNavError('palette.trash', err)) },
    ]

    // Bound app-wide once the main window is up (the current or last-used project).
    const newSession: PaletteCommand[] = isMenuActionBound('file.newSession')
      ? [{ id: 'file.newSession', group: 'session', label: t('menu.newSession'), icon: Plus, run: () => runMenuAction('file.newSession') }]
      : []
    const nextUnread: PaletteCommand = {
      id: 'session.nextUnread', group: 'session', label: t('palette.nextUnread'), icon: BellDot, run: openNextUnread,
    }
    const sessions: PaletteCommand[] = [...runs.runMeta.values()]
      .filter((r) => projectName.has(r.project_id))
      .sort((a, b) => runActivityAt(b).localeCompare(runActivityAt(a)))
      .slice(0, MAX_SESSIONS)
      .map((r) => ({
        id: `session:${r.id}`,
        group: 'session',
        label: r.title?.trim() || t('palette.untitledSession'),
        detail: projectName.get(r.project_id),
        // Archived sessions stay findable here (CA-08), marked as such.
        badge: r.archived_at ? t('run.archive.chip') : undefined,
        icon: MessageSquare,
        run: () => openSession(r.id, r.project_id),
      }))

    // Hidden projects stay out (UX-08); their sessions above still show.
    const projectItems: PaletteCommand[] = projects.projects.filter((p) => !p.hidden).map((p) => ({
      id: `project:${p.id}`,
      group: 'project',
      label: p.name,
      detail: p.path,
      icon: FolderOpen,
      run: () => router.push(`/projects/${p.id}`).catch((err) => logNavError('palette.project', err)),
    }))

    const settings: PaletteCommand[] = SETTINGS_SECTIONS.map((s) => ({
      id: `settings.${s.id}`,
      group: 'settings',
      label: t(s.labelKey),
      detail: `${t('nav.settings')} · ${t(groupLabelKey(s.group))}`,
      icon: s.icon,
      feature: 'feature' in s ? s.feature : undefined,
      run: () => router.push(`/settings/${s.id}`).catch((err) => logNavError('palette.settings', err)),
    }))

    // An item whose feature is off is only listed while searching
    // (lib/commandPalette): marked, and it opens its switch in Settings ›
    // Features instead of the screen that would turn the user away.
    return [...nav, ...newSession, nextUnread, ...sessions, ...projectItems, ...settings].map((item) => {
      const flip = paletteTarget(item, features.tree)
      return flip === null ? item : { ...item, badge: t('palette.off'), off: true, run: () => openFeatures(flip) }
    })
  })

  return { items }
}
