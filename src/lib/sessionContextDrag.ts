// Dragging History sessions onto a composer (SE-17).
//
// A pointer-driven drag, not HTML5 DnD, for the reason fileTreeDnd.ts gives:
// Tauri's native drag-drop handler claims every drag over the webview on macOS,
// so HTML5 drag events never reach the page. A press on a row starts nothing
// until the pointer travels SESSION_DRAG_THRESHOLD_PX, so clicks, selection
// gestures and the context menu stay as they were. Composers register their
// drop zone element; the zone under the pointer is found by hit-testing
// `[data-session-drop]`, so each composer gets only its own drops.
// Only run ids move here: nothing reads any session's content.
import { shallowRef } from 'vue'
import { pastDragThreshold } from './sessionContextDrop'

export const SESSION_DROP_ATTR = 'data-session-drop'

/** `focusedAtStart`: the element that had focus when the press began (before the press moved it). */
export type SessionDropHandler = (ids: string[], focusedAtStart: Element | null) => void

/** Ghost state: first title, how many more, pointer position. */
export const sessionDrag = shallowRef<{ title: string; more: number; x: number; y: number } | null>(null)
/** The zone under the pointer during a drag (the composer highlights when it is its own). */
export const sessionDropOver = shallowRef<HTMLElement | null>(null)

const handlers = new Map<HTMLElement, SessionDropHandler>()

/** A composer's drop zone; returns the unregister. */
export function registerSessionDropZone(el: HTMLElement, onDrop: SessionDropHandler): () => void {
  handlers.set(el, onDrop)
  return () => {
    if (handlers.get(el) === onDrop) handlers.delete(el)
  }
}

/** The registered zone under a viewport point, or null. */
export function sessionDropZoneAt(x: number, y: number): HTMLElement | null {
  const zone = document.elementFromPoint(x, y)?.closest<HTMLElement>(`[${SESSION_DROP_ATTR}]`)
  return zone && handlers.has(zone) ? zone : null
}

/**
 * Begin a potential drag from a row's pointerdown. Release over a zone calls
 * its handler; Esc, a cancelled pointer, the window losing focus or a release
 * anywhere else ends it with no effect. The returned flag tells the row to
 * swallow the click that follows a real drag.
 */
export function startSessionDrag(e: PointerEvent, source: { ids: string[]; title: string }): { dragged: () => boolean } {
  const startX = e.clientX
  const startY = e.clientY
  const focusedAtStart = document.activeElement
  let dragging = false

  function onMove(ev: PointerEvent) {
    if (!dragging) {
      if (!pastDragThreshold(ev.clientX - startX, ev.clientY - startY)) return
      dragging = true
      document.body.style.cursor = 'grabbing'
      document.body.style.userSelect = 'none'
    }
    sessionDrag.value = { title: source.title, more: source.ids.length - 1, x: ev.clientX, y: ev.clientY }
    sessionDropOver.value = sessionDropZoneAt(ev.clientX, ev.clientY)
  }

  function cleanup() {
    window.removeEventListener('pointermove', onMove)
    window.removeEventListener('pointerup', onUp)
    window.removeEventListener('pointercancel', cleanup)
    window.removeEventListener('keydown', onKey, true)
    window.removeEventListener('blur', cleanup)
    if (dragging) {
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
    }
    sessionDrag.value = null
    sessionDropOver.value = null
  }

  function onUp() {
    const zone = dragging ? sessionDropOver.value : null
    cleanup()
    if (zone) handlers.get(zone)?.(source.ids, focusedAtStart)
  }

  // Capture + stopPropagation: the History selection's own Esc (a window bubble
  // listener) must not also clear the selection when Esc only cancels the drag.
  function onKey(ev: KeyboardEvent) {
    if (ev.key !== 'Escape' || !dragging) return
    ev.stopPropagation()
    cleanup()
  }

  window.addEventListener('pointermove', onMove)
  window.addEventListener('pointerup', onUp)
  window.addEventListener('pointercancel', cleanup)
  window.addEventListener('keydown', onKey, true)
  window.addEventListener('blur', cleanup)
  return { dragged: () => dragging }
}
