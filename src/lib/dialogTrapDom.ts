/**
 * The DOM half of lib/dialogTrap: Tab / Shift+Tab on the live page, for the window key
 * listener of a layer that knows whether it is the top dialog (ui/Modal, the image
 * viewers, the Mermaid full view).
 */
import { tabbablesIn, tabTargets } from './dialogTrap.ts'

/** Tab and Shift+Tab cycle through `panel`'s controls while it is the top dialog and never
 *  reach the page behind; any other key, or a layer that is not on top, is left alone. */
export function trapTab(e: KeyboardEvent, s: { isTop: boolean; panel: HTMLElement | null | undefined }): void {
  const { panel } = s
  const targets = tabTargets(e, {
    isTop: s.isTop,
    panel,
    active: document.activeElement,
    body: document.body,
    tabbables: () => (panel ? tabbablesIn(panel, (el) => getComputedStyle(el).visibility) : []),
  })
  if (!targets) return
  e.preventDefault()
  // A control can still refuse focus: the next one in line gets it, the panel last.
  for (const el of targets) {
    el.focus()
    if (document.activeElement === el) return
  }
}
