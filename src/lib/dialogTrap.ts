/**
 * Focus stays with the top dialog (WAI-ARIA dialog pattern): when it opens, focus
 * moves into it unless the dialog's own code already put it there, and Tab /
 * Shift+Tab cycle through its controls, wrapping at the ends, so the page behind
 * the overlay is never reached. ui/Modal uses it; any layer that knows whether it
 * is on top can.
 *
 * Pure decisions over minimal element shapes (node-tested with fakes); the caller
 * reads the DOM and focuses the result.
 */
import { isImeKey } from './imeKey.ts'

type Contains = Pick<Node, 'contains'>
type Focusable = Pick<HTMLElement, 'focus'>

/** Elements that can be in the Tab order, in the order querySelectorAll returns them (DOM order).
 *  Known limit of a frame (the inline HTML preview in the full-screen message view):
 *  once focus is inside it, Tab belongs to the frame's document, and leaving it forward
 *  as the panel's last control goes to the page, as native Tab did before this trap. */
export const TABBABLE =
  'button, input, select, textarea, a[href], iframe, details > summary:first-of-type, audio[controls], video[controls], [tabindex], [contenteditable="true"]'

/** What `isTabbable` reads (an HTMLElement; fakes in node tests). */
export type TabbableCandidate = Pick<HTMLElement,
  'tabIndex' | 'isContentEditable' | 'getAttribute' | 'matches' | 'closest' | 'getClientRects'>

/** The computed `visibility` of an element (getComputedStyle in the app). */
export type VisibilityOf<E> = (el: E) => string

/** In the Tab order: tabindex ≥ 0 (a contenteditable field or media with controls
 *  without one counts: their tabIndex reads -1 per spec), enabled, not a hidden input, not inert, laid out
 *  (v-show / display:none leaves no box) and visible (`invisible` keeps the box, but
 *  the browser neither focuses it nor stops on it; visibility inherits, so the
 *  element's own computed value is enough). */
export function isTabbable<E extends TabbableCandidate>(el: E, visibilityOf: VisibilityOf<E>): boolean {
  const inOrder = el.tabIndex >= 0 ||
    (el.getAttribute('tabindex') === null && (el.isContentEditable || el.matches('audio[controls], video[controls]')))
  return inOrder && !el.matches(':disabled, input[type="hidden"]') && !el.closest('[inert]') &&
    el.getClientRects().length > 0 && visibilityOf(el) === 'visible'
}

/** The tabbable elements inside `root`, DOM order. */
export function tabbablesIn(root: Pick<ParentNode, 'querySelectorAll'>, visibilityOf: VisibilityOf<HTMLElement>): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(TABBABLE)].filter((el) => isTabbable(el, visibilityOf))
}

/** The element Tab or Shift+Tab lands on, wrapping round; `current` is -1 when focus is outside the list. */
export function nextFocusIndex(current: number, count: number, backwards: boolean): number {
  if (count <= 0) return -1
  if (current < 0 || current >= count) return backwards ? count - 1 : 0
  return (current + (backwards ? -1 : 1) + count) % count
}

/** Pure: what to focus once an opening dialog has rendered — its panel, or null (leave focus alone). */
export function openFocusTarget<P extends Contains & Focusable>(s: {
  open: boolean
  /** Null while not rendered. */
  panel: P | null | undefined
  isTop: boolean
  active: Element | null
}): P | null {
  if (!s.open || !s.panel || !s.isTop) return null
  // The dialog's own code chose a field or a button: it knows better.
  if (s.active && s.panel.contains(s.active)) return null
  return s.panel
}

/** The key fields `tabTargets` reads. */
export type TabKey = Pick<KeyboardEvent,
  'key' | 'shiftKey' | 'ctrlKey' | 'altKey' | 'metaKey' | 'isComposing' | 'keyCode' | 'defaultPrevented'>

type Target = Element & Focusable

/** Pure: where Tab / Shift+Tab goes in the top dialog, or null (leave the key alone). A
 *  non-null result means: preventDefault, then focus the first one that takes focus. It
 *  lists every control from the next one on, in the key's direction, then the panel: a
 *  control can still refuse focus (a state the filter cannot see), and the key must
 *  never go dead or leave the dialog. */
export function tabTargets(e: TabKey, s: {
  isTop: boolean
  panel: Target | null | undefined
  active: Element | null
  body: Element | null
  /** The panel's tabbable elements (tabbablesIn); read only when the key is ours. */
  tabbables: () => readonly Target[]
}): Target[] | null {
  // Not ours: another key, a modified or IME Tab, or one a handler inside took (a field that indents).
  if (e.key !== 'Tab' || e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || isImeKey(e)) return null
  if (!s.isTop || !s.panel) return null
  // A WebKit click leaves focus on <body>; a step change can remove the focused element.
  const lost = !s.active || s.active === s.body || !s.active.isConnected
  // A layer of its own outside the panel (a teleported list, menu or popover) keeps its keys.
  if (!lost && !s.panel.contains(s.active)) return null
  const items = s.tabbables()
  const out: Target[] = []
  let at = lost ? -1 : items.findIndex((el) => el === s.active)
  for (let i = 0; i < items.length; i++) {
    at = nextFocusIndex(at, items.length, e.shiftKey)
    out.push(items[at])
  }
  out.push(s.panel)
  return out
}
