/**
 * Focus goes back to whatever opened a dialog when it closes (WAI-ARIA dialog
 * pattern), so a keyboard or screen-reader user keeps their place instead of
 * landing on <body>. ui/Modal, ui/Drawer and the image viewers track each opening;
 * an open menu (ui/DropdownMenu, ui/ContextMenu) registers where focus goes when it
 * closes, so a dialog one of its items opens returns there (the ⋯ trigger, the row a
 * context menu came from), not to the row that is about to unmount.
 *
 * The decisions are pure functions (node-tested with a fake document); the
 * stateful part keeps the open dialogs and menus of this window.
 */
import { nextTick } from 'vue'
import { hasOpenModal, isTopModal } from './modalStack.ts'

type FocusDoc = Pick<Document, 'activeElement' | 'body' | 'querySelector'>
type Contains = Pick<Node, 'contains'>
/** A panel while it is rendered (a template ref). */
type PanelRef = () => Element | null | undefined

/** Top-most dialog still open: its panel, 'unknown' (an open layer that does not give
 *  its element, e.g. WindowsOverlay), or null (none). */
export type TopDialog = Contains | 'unknown' | null

/** One opening of a dialog. */
export interface OpenDialog { opener: HTMLElement | null; seq: number; panel: PanelRef }

/** An open menu: its panel and where focus goes when it closes (its trigger). */
export interface OpenMenu { panel: PanelRef; returnTo: () => HTMLElement | null | undefined }

// Duck-typed rather than `instanceof HTMLElement`, so node tests can use fakes.
function canTakeFocus(el: HTMLElement | null | undefined): el is HTMLElement {
  return !!el && el.isConnected && !el.matches(':disabled')
}

function isFocusable(el: Element): el is HTMLElement {
  return typeof (el as Partial<HTMLElement>).focus === 'function'
}

// Focus must never go behind a dialog that owns the keyboard.
function blockedBy(top: TopDialog, el: HTMLElement): boolean {
  return top === 'unknown' || (!!top && !top.contains(el))
}

/** Pure: where focus goes when a dialog closes — its opener, or null (leave focus alone). */
export function focusReturnTarget(s: {
  opener: HTMLElement | null
  /** `activeElement` when the return runs. */
  active: Element | null
  body: Element | null
  /** The closing dialog's panel, taken before it unmounted. */
  closedPanel: Contains | null
  top: TopDialog
}): HTMLElement | null {
  if (!canTakeFocus(s.opener)) return null
  // The action moved focus on (a field that focuses itself, a new view): it knows better.
  if (s.active && s.active !== s.body && !s.closedPanel?.contains(s.active)) return null
  if (blockedBy(s.top, s.opener)) return null
  return s.opener
}

/**
 * Pure: the dialog opened after `closing` whose own opener is gone, none or inside
 * the closing dialog, newest first. It inherits `closing.opener`, so a chain of
 * dialogs (a palette row that opens a confirm) ends where the first one started.
 * A dialog opened before `closing` never inherits: it keeps its own place.
 */
export function heirOf<T extends Pick<OpenDialog, 'opener' | 'seq'>>(
  closing: T,
  open: Iterable<T>,
  closedPanel: Contains | null,
): T | null {
  if (!closing.opener?.isConnected) return null
  const later = [...open].filter((d) => d.seq > closing.seq).sort((a, b) => b.seq - a.seq)
  return later.find((d) => !d.opener?.isConnected || !!closedPanel?.contains(d.opener)) ?? null
}

/** Pure: what a dialog opening now records as its opener — also the return target a
 *  point-anchored menu records as it opens. Focus inside an open menu resolves to that
 *  menu's return target; <body> or nothing → null. */
export function openerFor(active: Element | null, body: Element | null, menus: Iterable<OpenMenu>): HTMLElement | null {
  if (!active || active === body) return null
  for (const m of menus) if (m.panel()?.contains(active)) return m.returnTo() ?? null
  return isFocusable(active) ? active : null
}

const openDialogs = new Map<symbol, OpenDialog>()
const openMenus = new Set<OpenMenu>()
let seq = 0

/** An open menu registers its return target while open; returns the unregister function. */
export function registerMenu(menu: OpenMenu): () => void {
  openMenus.add(menu)
  return () => { openMenus.delete(menu) }
}

function topDialog(doc: FocusDoc, closing: Contains | null = null): TopDialog {
  if (hasOpenModal()) {
    for (const [id, d] of openDialogs) if (isTopModal(id)) return d.panel() ?? 'unknown'
    return 'unknown'
  }
  // A layer outside lib/modalStack (a drawer, an image lightbox) still owns the keyboard —
  // except the closing drawer's own panel, still in the page during its leave transition.
  const layer = doc.querySelector('[aria-modal="true"]')
  return layer === closing ? null : layer
}

/**
 * Focus tracking for one dialog. `id` is the id the dialog pushes to lib/modalStack, or
 * any unique symbol for a layer outside the stack (its aria-modal panel makes it the top
 * layer while open); `panel` returns its `role="dialog"` element while rendered. Call
 * `opened()` when it opens and `closed()` when it closes or unmounts while open, both
 * before the render that adds / removes the panel (a sync watcher, `onBeforeUnmount`):
 * the return runs once that render has run, so focus an action set in the same render
 * stays.
 */
export function trackDialogFocus(id: symbol, panel: PanelRef, doc: FocusDoc = document): { opened(): void; closed(): void } {
  return {
    opened() {
      openDialogs.set(id, { opener: openerFor(doc.activeElement, doc.body, openMenus), seq: ++seq, panel })
    },
    closed() {
      const me = openDialogs.get(id)
      if (!me) return
      openDialogs.delete(id)
      const closedPanel = me.panel() ?? null
      void nextTick(() => {
        const heir = heirOf(me, openDialogs.values(), closedPanel)
        if (heir) {
          heir.opener = me.opener
          return
        }
        focusReturnTarget({ opener: me.opener, active: doc.activeElement, body: doc.body, closedPanel, top: topDialog(doc, closedPanel) })?.focus()
      })
    },
  }
}

/** Focus `target` now if focus is inside `container` — or, with `lostToBody`, fell to
 *  <body> (WebKit does not focus a clicked menu row) — and no dialog above it owns the
 *  keyboard: a menu closing by an item, Esc or Tab (WAI-ARIA menu button). */
export function returnFocusFrom(
  container: Contains | null | undefined,
  target: HTMLElement | null | undefined,
  doc: FocusDoc = document,
  { lostToBody = false }: { lostToBody?: boolean } = {},
): void {
  const active = doc.activeElement
  const lost = lostToBody && (!active || active === doc.body)
  if (!lost && (!active || !container?.contains(active))) return
  if (!canTakeFocus(target)) return
  // A dialog the item opened may already be on top (it rendered before this close ran).
  if (blockedBy(topDialog(doc), target)) return
  target.focus()
}
