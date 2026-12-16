import type { DesktopOs } from './terminalApps.ts'

interface CloseWindowKeyEvent {
  code: string
  ctrlKey: boolean
  metaKey: boolean
  shiftKey: boolean
  altKey: boolean
  repeat: boolean
  defaultPrevented: boolean
}

/**
 * Ctrl+W as "close this window", Windows / Linux only: macOS has ⌘W as the native
 * Close Window item, which closes the key window itself. Off macOS the menu item
 * has no accelerator and only the main window carries a menu, so one webview
 * handler (lib/windowClose) owns the chord in every window. A key that was
 * already handled (the shortcut recorder) or that is held down does not count.
 */
export function isCloseWindowKey(ev: CloseWindowKeyEvent, os: DesktopOs): boolean {
  if (os === 'macos' || ev.defaultPrevented || ev.repeat) return false
  return ev.ctrlKey && !ev.metaKey && !ev.shiftKey && !ev.altKey && ev.code === 'KeyW'
}
