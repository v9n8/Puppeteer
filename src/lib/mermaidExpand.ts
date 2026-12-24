// Full-window view of one rendered Mermaid diagram, opened by the expand button
// of its zoom toolbar (see src/lib/mermaidZoom.ts).
//
// The toolbar lives in v-html output, not in a Vue component, so the overlay is
// plain DOM on <body>. It shows a clone of the diagram's <svg> instead of the
// live node: the source block is re-rendered while a message streams or a file
// reloads, and that must neither break the open view nor lose the diagram from
// the page. The clone keeps mermaid's ids: its `#id`-scoped styles match it too,
// and `url(#…)` markers point at identical defs (the source's, or its own once
// the source is gone).

import { i18n } from '@/i18n/core'
import { addKeydownNextTick } from './deferredListener'
import { trapTab } from './dialogTrapDom'
import { isImeKey } from './imeKey'
import { enableMermaidZoom } from './mermaidZoom'
import { isTopModal, pushModal, removeModal } from './modalStack'

const CLOSE_ICON =
  '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>'

interface OpenView {
  overlay: HTMLElement
  id: symbol
  removeKey: () => void
  trigger: HTMLElement
}

// Only one view at a time: it covers the whole window, so a second expand
// button cannot be reached while it is open.
let current: OpenView | null = null

function el(tag: string, className: string): HTMLElement {
  const node = document.createElement(tag)
  node.className = className
  return node
}

/** Opens `block`'s rendered diagram over the whole window; `trigger` gets focus back on close. */
export function openMermaidExpand(block: HTMLElement, trigger: HTMLElement): void {
  if (current) return
  const svg = block.querySelector<SVGElement>('.mermaid-render > svg')
  if (!svg) return

  const overlay = el('div', 'mermaid-expand')
  overlay.setAttribute('role', 'dialog')
  overlay.setAttribute('aria-modal', 'true')
  const panel = overlay.appendChild(el('div', 'mermaid-expand-panel'))

  const closeLabel = i18n.global.t('common.close')
  const closeBtn = el('button', 'mermaid-expand-close') as HTMLButtonElement
  closeBtn.type = 'button'
  closeBtn.title = closeLabel
  closeBtn.setAttribute('aria-label', closeLabel)
  closeBtn.innerHTML = CLOSE_ICON
  closeBtn.addEventListener('click', () => closeMermaidExpand())
  panel.appendChild(closeBtn)

  const diagram = panel.appendChild(el('div', 'mermaid-diagram'))
  const render = diagram.appendChild(el('div', 'mermaid-render'))
  const clone = svg.cloneNode(true) as SVGElement
  // Mermaid caps the width inline; the overlay CSS fits the clone to the panel
  // through its viewBox instead.
  clone.style.removeProperty('max-width')
  render.appendChild(clone)

  // A click that lands on the dimmed frame itself closes; clicks in the panel do not.
  overlay.addEventListener('click', (e) => {
    if (e.target === overlay) closeMermaidExpand()
  })

  const id = Symbol('mermaid-expand')
  overlay.style.zIndex = String(pushModal(id))
  // Same rules as Modal.vue: only the top dialog takes Escape and Tab, an Esc that
  // cancels IME text is not a close, and the listener goes on one tick late.
  const removeKey = addKeydownNextTick(window, (e) => {
    if (isImeKey(e)) return
    if (e.key === 'Escape' && isTopModal(id)) closeMermaidExpand()
    else if (e.key === 'Tab') trapTab(e, { isTop: isTopModal(id), panel: overlay })
  })
  current = { overlay, id, removeKey, trigger }

  document.body.appendChild(overlay)
  // Nothing to scroll behind the diagram here, so a plain wheel zooms.
  enableMermaidZoom(diagram, { wheelZoom: true })
  closeBtn.focus()
}

/** Closes the open view, if any, and returns focus to its expand button. */
export function closeMermaidExpand(): void {
  if (!current) return
  const { overlay, id, removeKey, trigger } = current
  current = null
  removeKey()
  removeModal(id)
  overlay.remove()
  // The source message may have been re-rendered away meanwhile.
  if (trigger.isConnected) trigger.focus()
}
