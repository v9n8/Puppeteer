// Keyboard access for file links in rendered prose (`.file-link[data-file-path]`,
// lib/fileLinks): a link is a Tab stop, and Enter on it replays a click so the
// container's click handler opens it — one code path for mouse and keyboard.
// No Vue / Tauri imports: StreamLog also renders in the phone Controller.
import { isImeKey } from './imeKey.ts'

/** A prose file link joins the Tab order like a web link (role link: Enter opens it). */
export function markFileLinkFocusable(el: Pick<Element, 'setAttribute'>): void {
  el.setAttribute('tabindex', '0')
  el.setAttribute('role', 'link')
}

export function unmarkFileLink(el: Pick<Element, 'removeAttribute'>): void {
  el.removeAttribute('tabindex')
  el.removeAttribute('role')
}

/** Container keydown listener: Enter on a file link clicks it. */
export function onFileLinkKeydown(e: KeyboardEvent): void {
  if (e.key !== 'Enter' || isImeKey(e)) return
  const target = e.target as HTMLElement | null
  if (!target?.matches?.('.file-link[data-file-path]')) return
  e.preventDefault()
  target.click()
}

/** One Enter listener per prose container (StreamLog's `v-file-links` mount). */
export function listenFileLinkKeys(el: Pick<HTMLElement, 'addEventListener'>): void {
  el.addEventListener('keydown', onFileLinkKeydown)
}
