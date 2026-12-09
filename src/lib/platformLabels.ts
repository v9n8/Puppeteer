/** Labels that differ per OS: the "Reveal in …" menu item and the shortcut modifier in hints. */
import { desktopOs, type DesktopOs } from './terminalApps.ts'

/** `files.tree.*` key of "Reveal in Finder / Show in Explorer / Show in folder". */
const REVEAL_KEY: Record<DesktopOs, string> = {
  macos: 'files.tree.revealInFinder',
  windows: 'files.tree.revealInExplorer',
  linux: 'files.tree.revealInFolder',
}

export function revealTreeKey(os: DesktopOs): string {
  return REVEAL_KEY[os]
}

/**
 * Fills `{mod}` in shortcut hints: `{mod}S` reads ⌘S on macOS, Ctrl+S elsewhere.
 * The "+" is part of the value because ⌘ takes none.
 */
export function modKey(os: DesktopOs = desktopOs(navigator.userAgent)): string {
  return os === 'macos' ? '⌘' : 'Ctrl+'
}
