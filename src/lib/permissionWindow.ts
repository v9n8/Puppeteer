// Pops a run's pending Claude permission / question prompt out into its OWN
// standalone OS window, docked against the right edge of the monitor the user is
// working on — so it reads like a side panel and never covers the chat, and the
// main window is never resized.
//
// There is ONE window PER run (deterministic label), so several runs asking at
// once — the main window, a popped-out session, or a conductor's workers — each
// get their own window answering their own run. The window loads the same SPA at
// `index.html?permissionWindow=1&runId=…`; App.vue detects the flag and renders a
// bare PermissionWindow that mirrors that run's head request. The global
// PermissionWindowManager owns the open/close lifecycle and the resolve logic.
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { invoke } from '@/lib/tauri'
import { closeAppWindow } from '@/lib/windowClose'
import { trackWindowForTray } from '@/lib/tray'
import { currentMonitorBounds } from '@/lib/windowCascade'
import { captureFocus, releaseFocus } from '@/lib/permissionFocus'
import {
  PERMISSION_WINDOW_MIN_HEIGHT,
  PERMISSION_WINDOW_WIDTH,
  permissionWindowPlacement,
} from '@/lib/permissionWindowSlot'

// Small deterministic string hash (djb2) → a stable, label-safe window id per run.
function hashLabel(s: string): string {
  let h = 5381
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) >>> 0
  return `permission-${h.toString(36)}`
}

/** The window label for a run's permission prompt. */
export function permissionWindowLabel(runId: string): string {
  return hashLabel(runId)
}

/** Note where focus is before the window `label` appears or comes back (macOS). */
export function capturePermissionFocus(label: string): Promise<void> {
  return captureFocus(invoke, label)
}

/**
 * Open (or focus) the permission window for one run.
 *
 * `slot` is the window's fixed place; slots fill the right edge leftward, then
 * wrap into rows lower down on the same monitor.
 */
export async function openPermissionWindow(
  runId: string,
  slot = 0,
  projectId?: string,
): Promise<WebviewWindow> {
  const label = permissionWindowLabel(runId)

  const existing = await WebviewWindow.getByLabel(label)
  if (existing) {
    try {
      await existing.unminimize()
      await existing.show()
      await existing.setFocus()
    } catch {
      /* window may be mid-teardown */
    }
    return existing
  }

  // Dock against the right edge of the monitor the user is working on, spanning
  // its height — a side panel beside the main window, which is never resized.
  const monitor = await currentMonitorBounds()
  const place = monitor ? permissionWindowPlacement(slot, monitor) : undefined
  const params = new URLSearchParams({ permissionWindow: '1', runId })
  await capturePermissionFocus(label)
  const win = new WebviewWindow(label, {
    url: `index.html?${params.toString()}`,
    // Neutral until the window names the request it shows (UX-135).
    title: 'Puppeteer',
    width: PERMISSION_WINDOW_WIDTH,
    height: place?.height ?? 640,
    minWidth: 360,
    minHeight: PERMISSION_WINDOW_MIN_HEIGHT,
    alwaysOnTop: true,
    ...(place ? { x: place.x, y: place.y } : {}),
  })
  win.once('tauri://error', (e) => {
    console.error('[permissionWindow] failed to open window', e)
  })
  // The run and Project let the Open windows overlay file the card and show its status.
  trackWindowForTray(win, { runId, ...(projectId ? { projectId } : {}) })
  return win
}

/**
 * Close the permission window for a run if it is open. `answered` = the user
 * answered in this window, so focus may go back to the app they came from.
 */
export async function closePermissionWindow(runId: string, answered = false): Promise<void> {
  try {
    const existing = await WebviewWindow.getByLabel(permissionWindowLabel(runId))
    if (!existing) return
    // Before the close: closing while Puppeteer is still the active app lets macOS
    // bring another Puppeteer window to the front.
    await releaseFocus(invoke, existing.label, answered)
    await closeAppWindow(existing.label)
  } catch {
    /* already gone */
  }
}
