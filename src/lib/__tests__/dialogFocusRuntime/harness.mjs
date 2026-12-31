// Shared harness of the focus runtime tests (dialogFocusRuntime, overlayFocusRuntime):
// the real SFCs are compiled by Vite and mounted by Vue's custom renderer on the
// in-memory element tree of ../codexContextRuntime/. The tree has no focus model,
// so a local wrapper of its node ops adds one, like a browser's: focus() works on a
// connected, enabled element; removing an element that holds focus drops it to
// <body>; the Tab order skips disabled, inert, hidden and tabindex="-1" elements.
// `startRuntime()` in the file's `before`, `stopRuntime()` in its `after`, then `mount()`.
import { installGlobals, body, findAll, flushFrames, nodeOps, textOf } from '../codexContextRuntime/dom.mjs'

installGlobals()
const { createRenderer, defineComponent, h, markRaw, nextTick, ref, watch } = await import('vue')
const { startVite } = await import('../codexContextRuntime/vite.mjs')
const { settle } = await import('../codexContextRuntime/desktop.mjs')

export { body, findAll, flushFrames, textOf, settle, defineComponent, h, nextTick, ref, watch }

export const T = { timeout: 120_000 }
globalThis.ResizeObserver = class { observe() {} disconnect() {} }

// ── Focus model ─────────────────────────────────────────────────────────────
const isCapture = (opt) => opt === true || !!opt?.capture
function isConnected(node) {
  for (let n = node; n; n = n.parentNode) if (n === body) return true
  return false
}
function hasAncestor(node, pred) {
  for (let n = node; n; n = n.parentNode) if (pred(n)) return true
  return false
}
// lib/dialogTrap's TABBABLE (dialogTrap.test.mjs pins the string): a dialog queries
// its controls with it.
const TABBABLE =
  'button, input, select, textarea, a[href], iframe, details > summary:first-of-type, audio[controls], video[controls], [tabindex], [contenteditable="true"]'
const NATIVE_CONTROLS = new Set(['BUTTON', 'INPUT', 'SELECT', 'TEXTAREA', 'IFRAME'])
const isDetailsSummary = (el) => el.tagName === 'SUMMARY' && el.parentNode?.tagName === 'DETAILS' &&
  el.parentNode.children.find((c) => c.tagName === 'SUMMARY') === el
const isMediaWithControls = (el) => (el.tagName === 'AUDIO' || el.tagName === 'VIDEO') && el.attrs.controls !== undefined
// Native tabIndex 0. Media with controls are in the Tab order but read -1, per spec.
const isNativeTabbable = (el) => NATIVE_CONTROLS.has(el.tagName) || isDetailsSummary(el) ||
  (el.tagName === 'A' && el.attrs.href !== undefined)
// Computed visibility, inherited: an inline style or Tailwind's `invisible` / `visible`
// on the element or the nearest ancestor that sets one.
function visibilityOf(el) {
  for (let n = el; n; n = n.parentNode) {
    if (n.style?.visibility) return n.style.visibility
    if (n.classList?.contains('invisible')) return 'hidden'
    if (n.classList?.contains('visible')) return 'visible'
  }
  return 'visible'
}
globalThis.getComputedStyle = (el) => ({ visibility: visibilityOf(el), getPropertyValue: () => '' })
function addFocus(el) {
  // Vue never wraps a real DOM element in a reactive proxy (`ref(el)` keeps the
  // element); a plain object it would, and `panel.value.contains(x)` would then
  // compare x with the proxy.
  markRaw(el)
  Object.defineProperty(el, 'isConnected', { get: () => isConnected(el), configurable: true })
  // A browser also refuses focus on an invisible element; `data-no-focus` stands for any
  // other state that refuses it while the Tab filter cannot tell.
  el.focus = () => {
    if (isConnected(el) && !el.disabled && visibilityOf(el) === 'visible' && el.attrs['data-no-focus'] === undefined) {
      document.activeElement = el
    }
  }
  Object.defineProperty(el, 'tabIndex', {
    get: () => (el.attrs.tabindex !== undefined ? Number(el.attrs.tabindex) : isNativeTabbable(el) ? 0 : -1),
    configurable: true,
  })
  // Text selection is not modelled (usePageFind selects the query on open).
  if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') el.select = () => {}
  Object.defineProperty(el, 'isContentEditable', { get: () => el.attrs.contenteditable === 'true', configurable: true })
  // display:none (v-show) leaves no layout box.
  el.getClientRects = () => (hasAncestor(el, (n) => n.style?.display === 'none') ? [] : [{}])
  const closest = el.closest.bind(el)
  el.closest = (selector) => {
    if (selector === '[inert]') return hasAncestor(el, (n) => n.attrs?.inert !== undefined) ? {} : null
    // A menu's submenu (ContextMenu, DropdownMenu).
    if (selector === '[data-submenu-panel]') {
      for (let n = el; n; n = n.parentNode) if (n.attrs?.['data-submenu-panel'] !== undefined) return n
      return null
    }
    // The ui/Modal panel around a dialog's own content (MessageFullscreen).
    if (selector === '[role="dialog"]') {
      for (let n = el; n; n = n.parentNode) if (n.attrs?.role === 'dialog') return n
      return null
    }
    return closest(selector)
  }
  // Element listeners for the capture phase run on the way down (`fire`); the
  // element tree itself has one phase only.
  el.captureHandlers = {}
  const listen = el.addEventListener.bind(el)
  const unlisten = el.removeEventListener.bind(el)
  el.addEventListener = (type, fn, opt) => (isCapture(opt) ? (el.captureHandlers[type] ??= new Set()).add(fn) : listen(type, fn))
  el.removeEventListener = (type, fn, opt) => (isCapture(opt) ? el.captureHandlers[type]?.delete(fn) : unlisten(type, fn))
  el.matches = (selector) => {
    if (selector === ':disabled') return el.disabled
    if (selector === ':disabled, input[type="hidden"]') return el.disabled || (el.tagName === 'INPUT' && el.attrs.type === 'hidden')
    if (selector === 'audio[controls], video[controls]') return isMediaWithControls(el)
    if (selector === '[role^="menuitem"]') return String(el.attrs.role ?? '').startsWith('menuitem')
    throw new Error(`matches: selector not modelled: ${selector}`)
  }
  const query = el.querySelector.bind(el)
  el.querySelector = (selector) => {
    // DropdownMenu's trigger lookup.
    if (selector === 'button, [href], [tabindex]:not([tabindex="-1"])') {
      return findAll(el, (n) => n !== el && n.nodeType === 1 &&
        (n.tagName === 'BUTTON' || n.attrs.href !== undefined ||
          (n.attrs.tabindex !== undefined && String(n.attrs.tabindex) !== '-1')))[0] ?? null
    }
    return query(selector)
  }
  const queryAll = el.querySelectorAll.bind(el)
  el.querySelectorAll = (selector) => {
    if (selector === TABBABLE) {
      return findAll(el, (n) => n !== el && n.nodeType === 1 &&
        (isNativeTabbable(n) || isMediaWithControls(n) || n.attrs.tabindex !== undefined || n.attrs.contenteditable === 'true'))
    }
    // The menu rows ↑ ↓ walk (DropdownMenu, ContextMenu).
    if (selector === 'button:not(:disabled)') return findAll(el, (n) => n !== el && n.tagName === 'BUTTON' && !n.disabled)
    return queryAll(selector)
  }
  return el
}
addFocus(body)
const focusNodeOps = {
  ...nodeOps,
  createElement: (tag) => addFocus(nodeOps.createElement(tag)),
  remove(child) {
    const lost = child.contains(document.activeElement)
    nodeOps.remove(child)
    if (lost) document.activeElement = body
  },
}
const { createApp } = createRenderer(focusNodeOps)

// Document listeners (DropdownMenu's Esc / outside press), so `fire` can reach them
// after the bubbling path; dom.mjs keeps its own copy private.
const docListeners = {}
const addDocListener = document.addEventListener
const removeDocListener = document.removeEventListener
document.addEventListener = (type, fn, opt) => { (docListeners[type] ??= new Set()).add(fn); addDocListener(type, fn, opt) }
document.removeEventListener = (type, fn, opt) => { docListeners[type]?.delete(fn); removeDocListener(type, fn, opt) }
// Window listeners by phase: capture ones (ContextMenu, the image viewers) run before the
// element path, bubbling ones (Modal's Escape and Tab, Drawer's Escape) last.
const winListeners = { capture: {}, bubble: {} }
const phaseOf = (opt) => (isCapture(opt) ? 'capture' : 'bubble')
const addWinListener = window.addEventListener
const removeWinListener = window.removeEventListener
window.addEventListener = (type, fn, opt) => { (winListeners[phaseOf(opt)][type] ??= new Set()).add(fn); addWinListener(type, fn, opt) }
window.removeEventListener = (type, fn, opt) => { winListeners[phaseOf(opt)][type]?.delete(fn); removeWinListener(type, fn, opt) }

let vite, i18n
/** Starts Vite and loads lib/modalStack plus `sfcs` (name → repo path of a component);
 *  call it from the file's `before` hook (root hooks do not wait for each other). */
export async function startRuntime(sfcs) {
  vite = await startVite()
  const loaded = { modalStack: await vite.load('src/lib/modalStack.ts') }
  for (const [name, path] of Object.entries(sfcs)) loaded[name] = (await vite.load(path)).default
  ;({ i18n } = await vite.load('src/i18n/index.ts'))
  // The fake document has no selector engine: answer lib/dialogFocus's aria-modal lookup.
  document.querySelector = (selector) =>
    selector === '[aria-modal="true"]' ? findAll(body, (n) => n.attrs?.['aria-modal'] === 'true')[0] ?? null : null
  return loaded
}
export async function stopRuntime() { await vite?.close() }
/** A module of the running app by repo path (a composable, a lib), after `startRuntime()`:
 *  the same instance the mounted SFCs use. */
export const load = (path) => vite.load(path)

export async function mount(render) {
  const root = focusNodeOps.createElement('div')
  body.append(root)
  document.activeElement = body
  const app = createApp(defineComponent({ setup: () => render }))
  app.config.warnHandler = () => {}
  app.use(i18n)
  app.mount(root)
  await settle()
  return {
    unmount() {
      app.unmount()
      focusNodeOps.remove(root)
    },
  }
}

// Elements carry the whole app through Vue's back-references: compare short labels so a
// failing assertion does not try to print them.
export const label = (n) =>
  n === body ? 'body' : n ? `${n.tagName}[${n.attrs['data-t'] ?? n.attrs['aria-label'] ?? n.attrs.role ?? ''}]` : String(n)
export const byAttr = (name, value) => findAll(body, (n) => n.attrs?.[name] === value)[0] ?? null

/**
 * Dispatches an event at `target`: window capture listeners first, then the elements'
 * capture listeners down to `target` (added with `addEventListener(…, true)`; template
 * `.capture` handlers stay in the bubbling pass), then up from `target` to document,
 * then window bubble listeners; a stopped event goes no further.
 * With `checkpoint`, microtasks (Vue's render) run between the listeners of two
 * elements, as they do for a real user click or key in a browser; without it
 * everything runs in one go, as for a scripted `.click()`. Returns the event.
 */
export async function fire(target, type, init = {}, { checkpoint = false } = {}) {
  const event = {
    type, target, currentTarget: null, defaultPrevented: false, stopped: false, isComposing: false, keyCode: 0, ...init,
    stopPropagation() { this.stopped = true },
    stopImmediatePropagation() { this.stopped = true },
    preventDefault() { this.defaultPrevented = true },
  }
  const runHost = (host, listeners) => {
    if (event.stopped) return
    event.currentTarget = host
    for (const fn of [...(listeners[type] ?? [])]) fn(event)
  }
  runHost(window, winListeners.capture)
  const path = []
  for (let n = target; n; n = n.parentNode) path.push(n)
  for (const node of [...path].reverse()) {
    if (event.stopped) break
    const fns = [...(node.captureHandlers?.[type] ?? [])]
    if (!fns.length) continue
    event.currentTarget = node
    for (const fn of fns) fn(event)
  }
  for (const node of path) {
    if (event.stopped) break
    const fns = [...(node.handlers?.[type] ?? [])]
    if (!fns.length) continue
    event.currentTarget = node
    for (const fn of fns) fn(event)
    if (checkpoint) await nextTick()
  }
  runHost(document, docListeners)
  runHost(window, winListeners.bubble)
  return event
}
