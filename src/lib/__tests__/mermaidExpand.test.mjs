// Unit tests for lib/mermaidExpand.ts (full-window view of a rendered mermaid
// diagram) and the expand button lib/mermaidZoom.ts adds to the diagram toolbar.
// Run: node --test src/lib/__tests__/mermaidExpand.test.mjs
//
// No DOM library is installed, so a small fake DOM below covers what the two
// modules touch: elements, classes, styles, events, focus and simple selectors,
// plus what lib/dialogTrap reads for the Tab trap (tab order, layout, visibility).
import { test, beforeEach } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import { readFileSync } from 'node:fs'

// `@/i18n/core` builds a vue-i18n instance: swap it for a stub whose t() returns the key.
// Siblings are imported without an extension (Vite style): resolve them to `.ts`.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        if (spec === '@/i18n/core') {
          return { url: 'data:text/javascript,export const i18n = { global: { t: (k) => k } }', shortCircuit: true }
        }
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { enableMermaidZoom } = await import('../mermaidZoom.ts')
const { openMermaidExpand, closeMermaidExpand } = await import('../mermaidExpand.ts')
const { pushModal, removeModal, hasOpenModal } = await import('../modalStack.ts')
const { TABBABLE } = await import('../dialogTrap.ts')

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

// --- fake DOM -----------------------------------------------------------------

class FakeStyle {
  removeProperty(name) {
    delete this[name.replace(/-([a-z])/g, (_, c) => c.toUpperCase())]
  }
}

/** A node, then each of its ancestors up to the root. */
function* selfAndAncestors(node) {
  for (let n = node; n; n = n.parentNode) yield n
}

class FakeEl {
  constructor(tag) {
    this.tagName = tag.toUpperCase()
    this.children = []
    this.parentNode = null
    this.className = ''
    this.dataset = {}
    this.style = new FakeStyle()
    this.attrs = {}
    this.listeners = {}
    this.innerHTML = ''
  }
  get classList() {
    const list = () => this.className.split(/\s+/).filter(Boolean)
    return {
      contains: (c) => list().includes(c),
      add: (c) => { if (!list().includes(c)) this.className = [...list(), c].join(' ') },
      remove: (c) => { this.className = list().filter((x) => x !== c).join(' ') },
    }
  }
  get isConnected() {
    return [...selfAndAncestors(this)].at(-1) === document.documentElement
  }
  setAttribute(k, v) { this.attrs[k] = String(v) }
  getAttribute(k) { return this.attrs[k] ?? null }
  appendChild(c) {
    c.remove()
    c.parentNode = this
    this.children.push(c)
    return c
  }
  remove() {
    if (!this.parentNode) return
    const sib = this.parentNode.children
    sib.splice(sib.indexOf(this), 1)
    this.parentNode = null
  }
  contains(n) {
    for (; n; n = n.parentNode) if (n === this) return true
    return false
  }
  descendants() {
    return this.children.flatMap((c) => [c, ...c.descendants()])
  }
  // lib/dialogTrap's tab order: buttons are in it, other elements by a tabindex.
  get tabIndex() {
    if (this.attrs.tabindex !== undefined) return Number(this.attrs.tabindex)
    return this.tagName === 'BUTTON' ? 0 : -1
  }
  get isContentEditable() { return false }
  // Every element is laid out (nothing here is display:none).
  getClientRects() { return [{}] }
  // Supports `tag`, `.class`, `tag.class` joined by `>` (child) or space (descendant),
  // and the state selectors lib/dialogTrap asks about (none of which hold here).
  matches(sel) {
    if (sel === ':disabled, input[type="hidden"]' || sel === 'audio[controls], video[controls]' || sel === '[inert]') return false
    const parts = sel.trim().split(/\s*(>)\s*|\s+/).filter(Boolean)
    const one = (el, simple) => {
      const [tag, ...classes] = simple.split('.')
      return (!tag || el.tagName === tag.toUpperCase()) && classes.every((c) => el.classList.contains(c))
    }
    const up = selfAndAncestors(this)
    let el = up.next().value
    let i = parts.length - 1
    if (!one(el, parts[i--])) return false
    while (i >= 0) {
      const child = parts[i] === '>'
      if (child) i--
      const want = parts[i--]
      el = up.next().value
      if (child) {
        if (!el || !one(el, want)) return false
      } else {
        while (el && !one(el, want)) el = up.next().value
        if (!el) return false
      }
    }
    return true
  }
  querySelectorAll(sel) {
    if (sel === TABBABLE) return this.descendants().filter((d) => d.tagName === 'BUTTON' || d.attrs.tabindex !== undefined)
    return this.descendants().filter((d) => d.matches(sel))
  }
  querySelector(sel) { return this.querySelectorAll(sel)[0] ?? null }
  closest(sel) {
    for (const n of selfAndAncestors(this)) if (n.matches?.(sel)) return n
    return null
  }
  cloneNode(deep) {
    const c = new FakeEl(this.tagName)
    c.className = this.className
    c.dataset = { ...this.dataset }
    Object.assign(c.style, this.style)
    c.attrs = { ...this.attrs }
    c.innerHTML = this.innerHTML
    if (deep) for (const k of this.children) c.appendChild(k.cloneNode(true))
    return c
  }
  addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn) }
  removeEventListener(type, fn) {
    this.listeners[type] = (this.listeners[type] ?? []).filter((f) => f !== fn)
  }
  // Always bubbles, enough for click / wheel / keydown here.
  dispatchEvent(e) {
    e.target ??= this
    for (const n of selfAndAncestors(this)) {
      if (e.stopped) break
      for (const fn of [...(n.listeners?.[e.type] ?? [])]) fn(e)
    }
    return !e.defaultPrevented
  }
  focus() { document.activeElement = this }
  getBoundingClientRect() { return { left: 0, top: 0, width: 400, height: 300 } }
  setPointerCapture() {}
  releasePointerCapture() {}
}

const ev = (type, extra = {}) => ({
  type,
  defaultPrevented: false,
  stopped: false,
  preventDefault() { this.defaultPrevented = true },
  stopPropagation() { this.stopped = true },
  ...extra,
})

function freshDom() {
  const documentElement = new FakeEl('html')
  const body = documentElement.appendChild(new FakeEl('body'))
  globalThis.document = {
    documentElement,
    body,
    activeElement: null,
    createElement: (tag) => new FakeEl(tag),
  }
  globalThis.window = new FakeEl('window')
  globalThis.getComputedStyle = () => ({ visibility: 'visible' })
}

/** A diagram as mermaid.ts leaves it: `.mermaid-diagram > .mermaid-render > svg`. */
function renderedBlock({ withSvg = true } = {}) {
  const block = document.createElement('div')
  block.className = 'mermaid-diagram'
  const render = block.appendChild(document.createElement('div'))
  render.className = 'mermaid-render'
  if (withSvg) {
    const svg = render.appendChild(document.createElement('svg'))
    svg.setAttribute('id', 'mermaid-0')
    svg.setAttribute('viewBox', '0 0 1600 400')
    svg.style.maxWidth = '1600px'
    svg.appendChild(document.createElement('g'))
  } else {
    render.appendChild(document.createElement('pre')).className = 'mermaid-src'
  }
  document.body.appendChild(block)
  return block
}

const buttons = (el) => el.querySelectorAll('.mermaid-zoom-btn')
const overlays = () => document.body.children.filter((c) => c.classList.contains('mermaid-expand'))
const nextTick = () => new Promise((r) => setTimeout(r, 0))

/** Renders a block with the expand button wired to the real overlay and clicks it. */
function openFromButton() {
  const block = renderedBlock()
  enableMermaidZoom(block, { expand: { label: 'common.expand', open: openMermaidExpand } })
  const trigger = buttons(block).at(-1)
  trigger.dispatchEvent(ev('click'))
  return { block, trigger, overlay: overlays()[0] }
}

beforeEach(() => {
  closeMermaidExpand()
  freshDom()
})

// --- toolbar --------------------------------------------------------------------

test('a rendered diagram gets four buttons, the last one expands it', () => {
  const block = renderedBlock()
  const calls = []
  enableMermaidZoom(block, { expand: { label: 'Expand', open: (b, btn) => calls.push([b, btn]) } })
  const btns = buttons(block)
  assert.equal(btns.length, 4)
  const last = btns[3]
  assert.equal(last.getAttribute('aria-label'), 'Expand')
  last.dispatchEvent(ev('click'))
  assert.deepEqual(calls, [[block, last]])

  // The app passes the translated label and the overlay opener.
  const src = read('../mermaid.ts')
  assert.match(src, /i18n\.global\.t\('common\.expand'\)/)
  assert.match(src, /open:\s*openMermaidExpand/)
  assert.doesNotMatch(src, /enableMermaidZoom\(block\)/)
})

test('without the expand option the toolbar keeps its three buttons', () => {
  const block = renderedBlock()
  enableMermaidZoom(block)
  assert.equal(buttons(block).length, 3)
})

test('the zoom buttons are labelled in the UI language', () => {
  const block = renderedBlock()
  enableMermaidZoom(block)
  const keys = ['common.mermaid.zoomIn', 'common.mermaid.zoomOut', 'common.mermaid.resetZoom']
  assert.deepEqual(buttons(block).map((b) => b.getAttribute('aria-label')), keys)
  assert.deepEqual(buttons(block).map((b) => b.title), keys)
  const src = read('../mermaidZoom.ts')
  for (const english of ['Zoom in (Shift + scroll)', 'Zoom out (Shift + scroll)', 'Reset zoom']) {
    assert.ok(!src.includes(`'${english}'`), english)
  }
  for (const lang of ['en', 'vi']) {
    const { mermaid } = JSON.parse(read(`../../i18n/locales/${lang}/common.json`))
    for (const key of ['zoomIn', 'zoomOut', 'resetZoom']) assert.equal(typeof mermaid?.[key], 'string', `${lang} ${key}`)
  }
})

test('a diagram that failed to render gets no toolbar', () => {
  const block = renderedBlock({ withSvg: false })
  enableMermaidZoom(block, { expand: { label: 'Expand', open: () => assert.fail('no button expected') } })
  assert.equal(block.querySelector('.mermaid-zoom-controls'), null)
  assert.equal(buttons(block).length, 0)
})

// --- overlay life cycle ---------------------------------------------------------------

test('opening adds one overlay above the open dialogs and focuses its close button', () => {
  const other = Symbol('other dialog')
  const below = pushModal(other)
  const { block, trigger, overlay } = openFromButton()
  assert.equal(overlays().length, 1)
  assert.equal(overlay.getAttribute('role'), 'dialog')
  assert.equal(overlay.getAttribute('aria-modal'), 'true')
  assert.equal(Number(overlay.style.zIndex), below + 1)
  const close = overlay.querySelector('.mermaid-expand-close')
  assert.equal(close.getAttribute('aria-label'), 'common.close')
  assert.equal(document.activeElement, close)

  openMermaidExpand(block, trigger)
  assert.equal(overlays().length, 1, 'a second open is ignored')
  closeMermaidExpand()
  removeModal(other)
})

test('closing by the X removes the overlay and its stack entry and refocuses the trigger', () => {
  const { trigger, overlay } = openFromButton()
  assert.equal(hasOpenModal(), true)
  overlay.querySelector('.mermaid-expand-close').dispatchEvent(ev('click'))
  assert.equal(overlays().length, 0)
  assert.equal(overlay.isConnected, false)
  assert.equal(hasOpenModal(), false)
  assert.equal(document.activeElement, trigger)
})

test('Escape closes the overlay only while it is the top dialog', async () => {
  const { overlay } = openFromButton()
  await nextTick()
  const top = Symbol('dialog opened on top')
  pushModal(top)
  window.dispatchEvent(ev('keydown', { key: 'Escape' }))
  assert.equal(overlay.isConnected, true)

  removeModal(top)
  window.dispatchEvent(ev('keydown', { key: 'Escape', isComposing: true }))
  assert.equal(overlay.isConnected, true, 'an Esc that cancels IME text is not a close')
  window.dispatchEvent(ev('keydown', { key: 'Escape' }))
  assert.equal(overlay.isConnected, false)
  assert.equal(hasOpenModal(), false)
  assert.equal((window.listeners.keydown ?? []).length, 0, 'the key listener is removed')
})

test('the Escape that opened the overlay does not close it', () => {
  const { overlay } = openFromButton()
  window.dispatchEvent(ev('keydown', { key: 'Escape' }))
  assert.equal(overlay.isConnected, true)
})

test('Tab and Shift+Tab wrap inside the overlay while it is the top dialog', async () => {
  const { overlay } = openFromButton()
  await nextTick()
  const close = overlay.querySelector('.mermaid-expand-close')
  const tools = buttons(overlay)
  assert.equal(tools.length, 3)

  tools.at(-1).focus()
  const tab = ev('keydown', { key: 'Tab' })
  window.dispatchEvent(tab)
  assert.equal(tab.defaultPrevented, true, 'the overlay takes Tab')
  assert.equal(document.activeElement, close, 'Tab from the last control wraps to the close button')

  const back = ev('keydown', { key: 'Tab', shiftKey: true })
  window.dispatchEvent(back)
  assert.equal(back.defaultPrevented, true)
  assert.equal(document.activeElement, tools.at(-1), 'Shift+Tab from the close button wraps to the last control')
})

test('Tab is left alone while another dialog is on top of the overlay, and while IME text is composed', async () => {
  const { overlay } = openFromButton()
  await nextTick()
  const close = overlay.querySelector('.mermaid-expand-close')
  assert.equal(document.activeElement, close)

  const top = Symbol('dialog opened on top')
  pushModal(top)
  const covered = ev('keydown', { key: 'Tab' })
  window.dispatchEvent(covered)
  assert.equal(covered.defaultPrevented, false)
  assert.equal(document.activeElement, close)
  removeModal(top)

  const ime = ev('keydown', { key: 'Tab', isComposing: true })
  window.dispatchEvent(ime)
  assert.equal(ime.defaultPrevented, false)
  assert.equal(document.activeElement, close)

  const tab = ev('keydown', { key: 'Tab' })
  window.dispatchEvent(tab)
  assert.equal(tab.defaultPrevented, true, 'on top again, the overlay takes Tab')
  assert.equal(document.activeElement, buttons(overlay)[0])
})

test('a backdrop click closes the overlay, a click inside the panel does not', () => {
  const { overlay } = openFromButton()
  overlay.querySelector('.mermaid-expand-panel').dispatchEvent(ev('click'))
  overlay.querySelector('svg').dispatchEvent(ev('click'))
  assert.equal(overlay.isConnected, true)
  overlay.dispatchEvent(ev('click'))
  assert.equal(overlay.isConnected, false)
})

test('the overlay holds a clone of the diagram without the width cap', () => {
  const { block, overlay } = openFromButton()
  const source = block.querySelector('.mermaid-render > svg')
  const clone = overlay.querySelector('.mermaid-diagram > .mermaid-render > svg')
  assert.ok(clone)
  assert.notEqual(clone, source)
  assert.equal(clone.style.maxWidth, undefined)
  assert.equal(source.style.maxWidth, '1600px', 'the source keeps its cap')
  assert.equal(clone.getAttribute('viewBox'), '0 0 1600 400')
  assert.equal(clone.children.length, 1, 'deep clone')
})

test('the overlay zooms on a plain wheel and has no expand button', () => {
  const { block, overlay } = openFromButton()
  assert.equal(buttons(overlay).length, 3)
  const clone = overlay.querySelector('svg')
  const before = clone.style.transform
  const wheel = ev('wheel', { deltaY: -200, clientX: 50, clientY: 50 })
  overlay.querySelector('.mermaid-render').dispatchEvent(wheel)
  assert.equal(wheel.defaultPrevented, true)
  assert.notEqual(clone.style.transform, before)

  // In the page a plain wheel still scrolls.
  const source = block.querySelector('.mermaid-render > svg')
  const pageBefore = source.style.transform
  const pageWheel = ev('wheel', { deltaY: -200, clientX: 50, clientY: 50 })
  block.querySelector('.mermaid-render').dispatchEvent(pageWheel)
  assert.equal(pageWheel.defaultPrevented, false)
  assert.equal(source.style.transform, pageBefore)
})

test('replacing the source diagram leaves the overlay untouched', () => {
  const { block, overlay } = openFromButton()
  const clone = overlay.querySelector('svg')
  const render = block.querySelector('.mermaid-render')
  render.querySelector('svg').remove()
  render.appendChild(document.createElement('svg'))
  block.remove()
  assert.equal(overlay.isConnected, true)
  assert.equal(overlay.querySelector('svg'), clone)
  assert.equal(clone.isConnected, true)
})

test('closing after the source was removed does not refocus a detached button', () => {
  const { block, overlay } = openFromButton()
  block.remove()
  document.activeElement = null
  closeMermaidExpand()
  assert.equal(overlay.isConnected, false)
  assert.equal(document.activeElement, null)
})

// --- strings and styles -------------------------------------------------------------

test('the expand label exists in both locales and close reuses the common key', () => {
  const en = JSON.parse(read('../../i18n/locales/en/common.json'))
  const vi = JSON.parse(read('../../i18n/locales/vi/common.json'))
  assert.equal(en.expand, 'Expand')
  assert.equal(vi.expand, 'Mở rộng')
  assert.equal(typeof en.close, 'string')
  assert.equal(typeof vi.close, 'string')
  assert.match(read('../mermaidExpand.ts'), /i18n\.global\.t\('common\.close'\)/)
})

test('the overlay styles fill the window and use theme colours', () => {
  const css = read('../../assets/main.css')
  const rule = (sel) => {
    const at = css.indexOf(`${sel} {`)
    assert.ok(at >= 0, `missing rule ${sel}`)
    return css.slice(at, css.indexOf('}', at))
  }
  assert.match(rule('.mermaid-expand'), /position:\s*fixed/)
  assert.match(rule('.mermaid-expand'), /inset:\s*0/)
  const panel = rule('.mermaid-expand-panel')
  assert.match(panel, /inset:\s*16px/)
  assert.match(panel, /hsl\(var\(--background\)\)/)
  assert.match(rule('.mermaid-expand .mermaid-render > svg'), /max-width:\s*none/)
})
