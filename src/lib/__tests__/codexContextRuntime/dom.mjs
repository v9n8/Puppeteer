// Minimal browser globals and an in-memory element tree for the Codex context
// runtime fixture. Vue's own `createRenderer` drives this tree, so compiled
// SFC templates, bindings and event listeners run for real; only layout
// (sizes, positions) and the frame clock are fake.

const listenersOf = new WeakMap()

class FakeNode {
  // The DOM's type constants (code compares `nodeType` against them).
  static ELEMENT_NODE = 1
  static TEXT_NODE = 3
  static COMMENT_NODE = 8

  constructor(tag, text = null) {
    this.tagName = tag ? tag.toUpperCase() : null
    this.nodeType = tag === '#comment' ? 8 : tag ? 1 : 3
    this.text = text
    this.attrs = {}
    this.style = {}
    this.children = []
    this.parentNode = null
    this.handlers = {}
    const classes = new Set()
    this.classList = {
      add: (...names) => names.forEach((n) => classes.add(n)),
      remove: (...names) => names.forEach((n) => classes.delete(n)),
      contains: (name) => classes.has(name) || this.className.split(/\s+/).includes(name),
    }
    this.transitionClasses = classes
  }
  get ownerDocument() { return globalThis.document }
  get offsetHeight() { return 0 }
  get className() {
    return [this.attrs.class ?? '', ...this.transitionClasses].join(' ').trim()
  }
  get textContent() {
    if (this.nodeType === 3) return this.text
    if (this.nodeType === 8) return ''
    return this.children.map((c) => c.textContent).join('')
  }
  set textContent(value) {
    this.children = value ? [Object.assign(new FakeNode(null, String(value)), { parentNode: this })] : []
  }
  get childNodes() { return this.children }
  get nodeValue() { return this.nodeType === 1 ? null : this.text }
  get firstChild() { return this.children[0] ?? null }
  get nextSibling() {
    if (!this.parentNode) return null
    const list = this.parentNode.children
    return list[list.indexOf(this) + 1] ?? null
  }
  get disabled() { return this.attrs.disabled !== undefined && this.attrs.disabled !== false }
  getAttribute(name) { return this.attrs[name] ?? null }
  setAttribute(name, value) { this.attrs[name] = String(value) }
  removeAttribute(name) { delete this.attrs[name] }
  contains(node) {
    for (let n = node; n; n = n.parentNode) if (n === this) return true
    return false
  }
  addEventListener(type, fn) { (this.handlers[type] ??= new Set()).add(fn) }
  removeEventListener(type, fn) { this.handlers[type]?.delete(fn) }
  // Layout is not modelled: menus open at the origin (stubbed positioning).
  getBoundingClientRect() { return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 } }
  querySelector(selector) {
    if (selector === ':scope > :disabled') return this.children.find((c) => c.disabled) ?? null
    return null
  }
  querySelectorAll() { return [] }
  closest() { return null }
  append(...nodes) { for (const n of nodes) insert(n, this) }
  removeChild(node) { remove(node); return node }
  replaceChildren(...nodes) {
    for (const c of [...this.children]) remove(c)
    this.append(...nodes)
  }
  focus() {}
  blur() {}
}

function insert(child, parent, anchor) {
  if (child.parentNode) remove(child)
  const at = anchor ? parent.children.indexOf(anchor) : -1
  if (at >= 0) parent.children.splice(at, 0, child)
  else parent.children.push(child)
  child.parentNode = parent
}
function remove(child) {
  const parent = child.parentNode
  if (!parent) return
  const at = parent.children.indexOf(child)
  if (at >= 0) parent.children.splice(at, 1)
  child.parentNode = null
}

function normalizeClass(value) {
  if (!value) return ''
  if (typeof value === 'string') return value
  if (Array.isArray(value)) return value.map(normalizeClass).filter(Boolean).join(' ')
  return Object.entries(value).filter(([, on]) => on).map(([name]) => name).join(' ')
}

function patchProp(el, key, _prev, next) {
  if (/^on[A-Z]/.test(key)) {
    const type = key.slice(2).replace(/(Once|Capture|Passive)+$/, '').toLowerCase()
    if (next) el.handlers[type] = new Set([].concat(next))
    else delete el.handlers[type]
    return
  }
  if (key === 'class') el.attrs.class = normalizeClass(next)
  else if (key === 'style') el.style = typeof next === 'object' && next ? { ...next } : {}
  else if (next === null || next === undefined || next === false) delete el.attrs[key]
  else el.attrs[key] = next === true ? '' : next
}

// v-live-html parses through a template. HTML is not parsed here: the whole
// string becomes one block that keeps it as an attribute, as the v-html prop
// does, so the host shows the newest string after every update.
function createTemplate() {
  const tpl = new FakeNode('template')
  tpl.content = { childNodes: [] }
  Object.defineProperty(tpl, 'innerHTML', {
    set(html) {
      const block = new FakeNode('div')
      block.attrs.innerHTML = html
      block.outerHTML = html
      tpl.content.childNodes = html ? [block] : []
    },
  })
  return tpl
}

export const body = new FakeNode('body')

export const nodeOps = {
  createElement: (tag) => new FakeNode(tag),
  createText: (text) => new FakeNode(null, text),
  createComment: (text) => Object.assign(new FakeNode('#comment'), { text }),
  setText: (node, text) => { node.text = text },
  setElementText: (el, text) => { el.textContent = text },
  insert,
  remove,
  parentNode: (node) => node.parentNode,
  nextSibling: (node) => node.nextSibling,
  querySelector: (selector) => (selector === 'body' ? body : null),
  setScopeId: (el, id) => { el.attrs[id] = '' },
  patchProp,
}

/** Dispatch a bubbling DOM-like event; a disabled control gets no click, as in a browser. */
export function dispatch(target, type, init = {}) {
  if (type === 'click' && target.disabled) return false
  const event = {
    type, target, currentTarget: null, defaultPrevented: false, propagationStopped: false, ...init,
    stopPropagation() { this.propagationStopped = true },
    stopImmediatePropagation() { this.propagationStopped = true },
    preventDefault() { this.defaultPrevented = true },
  }
  for (let node = target; node && !event.propagationStopped; node = node.parentNode) {
    event.currentTarget = node
    for (const fn of [...(node.handlers[type] ?? [])]) fn(event)
  }
  if (!event.propagationStopped) {
    for (const fn of [...(listenersOf.get(globalThis.document)?.[type] ?? [])]) fn(event)
  }
  return true
}

export function findAll(root, predicate, out = []) {
  if (predicate(root)) out.push(root)
  for (const child of root.children) findAll(child, predicate, out)
  return out
}
export const textOf = (node) => node.textContent.replace(/\s+/g, ' ').trim()

// ── Frame clock ─────────────────────────────────────────────────────────────
let frames = new Map()
let frameId = 0
/** Run every queued animation frame callback (and those they queue), like a few painted frames. */
export function flushFrames(rounds = 5) {
  for (let i = 0; i < rounds && frames.size; i++) {
    const due = frames
    frames = new Map()
    for (const fn of due.values()) fn(performance.now())
  }
}
export const pendingFrames = () => frames.size

// ── Globals ─────────────────────────────────────────────────────────────────
function eventHost(target) {
  const map = {}
  listenersOf.set(target, map)
  target.addEventListener = (type, fn) => { (map[type] ??= new Set()).add(fn) }
  target.removeEventListener = (type, fn) => { map[type]?.delete(fn) }
  target.dispatchEvent = () => true
  return target
}

class MemoryStorage {
  #data = new Map()
  get length() { return this.#data.size }
  key(i) { return [...this.#data.keys()][i] ?? null }
  getItem(k) { return this.#data.has(k) ? this.#data.get(k) : null }
  setItem(k, v) { this.#data.set(k, String(v)) }
  removeItem(k) { this.#data.delete(k) }
  clear() { this.#data.clear() }
}

const define = (name, value) =>
  Object.defineProperty(globalThis, name, { value, configurable: true, writable: true })

/** Install the globals the app modules read at import time. Call before loading any module. */
export function installGlobals({ search = '' } = {}) {
  const documentElement = new FakeNode('html')
  const document = eventHost({
    body, documentElement, hidden: false, visibilityState: 'visible', activeElement: null,
    hasFocus: () => true,
    createElement: (tag) => (tag === 'template' ? createTemplate() : new FakeNode(tag)),
    getElementById: () => null,
    querySelector: () => null,
    querySelectorAll: () => [],
  })
  eventHost(globalThis)
  define('window', globalThis)
  define('document', document)
  define('location', { search, hash: '', href: `http://fixture.invalid/${search}`, origin: 'http://fixture.invalid', pathname: '/' })
  define('history', { state: null, pushState() {}, replaceState() {} })
  define('localStorage', new MemoryStorage())
  define('sessionStorage', new MemoryStorage())
  define('innerWidth', 1280)
  define('innerHeight', 800)
  define('devicePixelRatio', 1)
  define('Node', FakeNode)
  define('Element', FakeNode)
  define('HTMLElement', FakeNode)
  define('HTMLInputElement', class extends FakeNode {})
  define('HTMLTextAreaElement', class extends FakeNode {})
  define('requestAnimationFrame', (fn) => { frames.set(++frameId, fn); return frameId })
  define('cancelAnimationFrame', (id) => { frames.delete(id) })
  define('getSelection', () => ({ isCollapsed: true, rangeCount: 0, toString: () => '', removeAllRanges() {} }))
  define('getComputedStyle', () => ({ getPropertyValue: () => '' }))
  define('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }))
  try {
    define('navigator', { ...globalThis.navigator, language: 'en', languages: ['en'], userAgent: 'fixture', platform: 'MacIntel', clipboard: {} })
  } catch {}
}
