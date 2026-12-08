// Opens the Notes screen (components/notes/NotesWorkspace.vue: regular notes,
// the secret notes vault, or both) where the user keeps it (lib/windowPlacement,
// the main window by default): the `/notes` screen of the main window, or THE
// Notes window (views/SecretNotesWindow.vue, `?secretNotesWindow=1[&scope=]
// [&projectId=][&id=]`). There is only ever ONE such window (fixed label); opening
// it again focuses it and re-points it (scope, project and / or the note to select).
// Every "open Notes / this note / Secret notes" in the app lands here.
//
// The window keeps the label of the Secret notes window it replaced: the vault
// commands (src-tauri/src/commands/secret_vault.rs) refuse every local webview but
// this window and the main window, and its text never gets the selection bar
// (lib/selectionSurface) nor a snapshot (lib/windowThumbs). From a remote-desktop
// window it opens as `remote-secret-notes`, driving the controlled Puppeteer's
// notes and vault through its bridge.
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { emit } from '@tauri-apps/api/event'
import { trackWindowForTray } from '@/lib/tray'
import { placementOptions, trackWindowBounds } from '@/lib/windowBounds'
import { SCREEN_OPEN_ROUTE, type ScreenOpenRoute, type ScreenTarget } from '@/lib/detachedScreens'
import { getOpenMode } from '@/lib/windowPlacement'
import type { Router } from 'vue-router'
import { popoutLabel, popoutUrl } from '@/lib/popout'
import { awaitWindowCreated } from '@/lib/windowCreateGuard'
import { NOTES_SCREEN_FEATURE } from '@/lib/featureGate'
import type { NotesSelect } from '@/lib/notesScope'
import { NOTES_PATH, notesPath } from '@/lib/screenRoutes'
import { useFeaturesStore } from '@/stores/features'

/** Window label of the Notes window; the backend allows the vault commands from this window only. */
export const SECRET_NOTES_WINDOW_LABEL = 'secret-notes'

export const notesTarget: ScreenTarget = {
  screen: 'notes',
  path: NOTES_PATH,
  openWindow: () => openNotesWindow(),
}

/** Sent to the already-open window: re-point it. */
export const SECRET_NOTES_WINDOW_SELECT = 'secret-notes-window:select'

/** Where to open Notes: a scope (Regular when unset), a project, a note. */
export type OpenNotesOptions = Pick<NotesSelect, 'scope' | 'projectId' | 'id'>

/** Open Notes where the user keeps it (the route guard decides the rest). */
export async function openNotes(router: Router, opts: OpenNotesOptions = {}): Promise<void> {
  if (getOpenMode('notes') === 'window') {
    await openNotesWindow(opts)
    return
  }
  await router.push(notesPath(opts)).catch(() => {})
}

/** The same from a window without this app's router (a pop-out): the main window opens the screen. */
export async function openNotesFromPopout(opts: OpenNotesOptions = {}): Promise<void> {
  if (getOpenMode('notes') === 'window') {
    await openNotesWindow(opts)
    return
  }
  await emit<ScreenOpenRoute>(SCREEN_OPEN_ROUTE, { path: notesPath(opts) })
}

/** Open (or focus) THE Notes window, whatever the saved choice says (Open in new window, the route guard). */
export async function openNotesWindow(opts: OpenNotesOptions = {}): Promise<WebviewWindow | null> {
  // Off (neither regular notes nor the vault): no window, whichever entry asked.
  if (!(await useFeaturesStore().isOnAfterLoad(NOTES_SCREEN_FEATURE))) return null
  const projectId = opts.projectId ?? null
  const scope = opts.scope ?? 'regular'
  const label = popoutLabel(SECRET_NOTES_WINDOW_LABEL)

  const existing = await WebviewWindow.getByLabel(label)
  if (existing) {
    try {
      await existing.unminimize()
      await existing.show()
      await existing.setFocus()
      // Each open starts on the scope it names (Regular when none). Selecting a
      // note leaves the project scope alone (the list widens its filter if it must).
      await emit(SECRET_NOTES_WINDOW_SELECT, {
        scope,
        projectId: opts.id ? undefined : projectId,
        id: opts.id ?? null,
      } satisfies NotesSelect)
    } catch {
      /* window may be mid-teardown */
    }
    return existing
  }

  const params = new URLSearchParams({ secretNotesWindow: '1' })
  if (scope !== 'regular') params.set('scope', scope)
  if (projectId) params.set('projectId', projectId)
  if (opts.id) params.set('id', opts.id)

  const win = new WebviewWindow(label, {
    url: popoutUrl(`index.html?${params.toString()}`),
    title: 'Notes — Puppeteer',
    minWidth: 760,
    minHeight: 480,
    // Where it was last left; the first time 1000 × 720 centred on the user's monitor.
    ...(await placementOptions('notes', { width: 1000, height: 720, minWidth: 760, minHeight: 480 })),
  })
  await awaitWindowCreated(win, 'secretNotesWindow')
  trackWindowForTray(win)
  trackWindowBounds(win, 'notes')
  return win
}
