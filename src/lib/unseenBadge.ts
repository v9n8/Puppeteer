/**
 * How each desktop OS shows the unread-Sessions count on the app icon (`useUnseenBadge`).
 */

import type { DesktopOs } from './terminalApps.ts'

export type BadgeMode = 'count' | 'overlay'

/** The macOS Dock and the Linux launcher (libunity) take a number; the Windows taskbar takes an overlay icon. */
export function badgeMode(os: DesktopOs): BadgeMode {
  return os === 'windows' ? 'overlay' : 'count'
}

/** Text drawn on the 16 px Windows overlay: none at 0, the digit up to 9, then "9+". */
export function overlayBadgeText(n: number): string | null {
  if (n <= 0) return null
  return n > 9 ? '9+' : String(n)
}
