/**
 * Open popovers and lists that close on Escape (composables/useEscapeClose), oldest
 * first. A list opened inside a popover sits above it: one Escape closes only the
 * newest, the next one the popover. Same shape as lib/modalStack.
 */
import { openModalCount } from './modalStack.ts'

// `modals`: how many dialogs were open when the layer opened. A dialog opened after
// it (⌘K over an open popover) sits on top, so that dialog takes the Escape first.
type Layer = { id: symbol; close: () => void; modals: number }
const stack: Layer[] = []

/** Adds `id` on top (moving it there if it was already open). */
export function pushEscapeLayer(id: symbol, close: () => void): void {
  removeEscapeLayer(id)
  stack.push({ id, close, modals: openModalCount() })
}

export function removeEscapeLayer(id: symbol): void {
  const i = stack.findIndex((l) => l.id === id)
  if (i >= 0) stack.splice(i, 1)
}

export function hasEscapeLayer(): boolean {
  return stack.length > 0
}

/**
 * Runs the newest layer's close. False when none is open or a dialog opened after it.
 * Does not pop: the owner leaves when its `open` turns false.
 */
export function closeTopEscapeLayer(): boolean {
  const top = stack[stack.length - 1]
  if (!top || openModalCount() > top.modals) return false
  top.close()
  return true
}
