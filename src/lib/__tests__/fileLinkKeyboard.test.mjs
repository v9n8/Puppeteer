// Unit tests for lib/fileLinkKeyboard.ts: file paths in a transcript are reachable
// and openable from the keyboard, and StreamLog's path controls are real buttons
// that are never nested in another button.
// Run: node --test src/lib/__tests__/fileLinkKeyboard.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { markFileLinkFocusable, onFileLinkKeydown, unmarkFileLink } from '../fileLinkKeyboard.ts'
import { listenFileLinkKeys, setFileLink } from '../fileLinks.ts'

function fakeEl(matching = true) {
  const attrs = new Map()
  const classes = new Set()
  const el = {
    attrs,
    clicks: 0,
    setAttribute: (k, v) => attrs.set(k, String(v)),
    removeAttribute: (k) => attrs.delete(k),
    classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c), contains: (c) => classes.has(c) },
    matches: (sel) => matching && sel === '.file-link[data-file-path]',
    click: () => { el.clicks++ },
  }
  return el
}

function keyEvent(key, target, extra = {}) {
  const ev = { key, target, isComposing: false, keyCode: 0, prevented: 0, ...extra }
  ev.preventDefault = () => { ev.prevented++ }
  return ev
}

test('markFileLinkFocusable makes a path a Tab stop announced as a link; unmarkFileLink undoes it', () => {
  const el = fakeEl()
  markFileLinkFocusable(el)
  assert.equal(el.attrs.get('tabindex'), '0')
  assert.equal(el.attrs.get('role'), 'link')
  unmarkFileLink(el)
  assert.equal(el.attrs.has('tabindex'), false)
  assert.equal(el.attrs.has('role'), false)
})

test('Enter on a file link replays a click once and takes the key', () => {
  const el = fakeEl()
  const ev = keyEvent('Enter', el)
  onFileLinkKeydown(ev)
  assert.equal(el.clicks, 1)
  assert.equal(ev.prevented, 1)
})

test('listenFileLinkKeys adds the Enter listener to a prose container', () => {
  const calls = []
  listenFileLinkKeys({ addEventListener: (...args) => calls.push(args) })
  assert.deepEqual(calls, [['keydown', onFileLinkKeydown]])
})

test('other keys, IME composition and non-link targets do nothing', () => {
  for (const ev of [
    keyEvent(' ', fakeEl()),
    keyEvent('Escape', fakeEl()),
    keyEvent('Enter', fakeEl(), { isComposing: true }),
    keyEvent('Enter', fakeEl(), { keyCode: 229 }),
    keyEvent('Enter', fakeEl(false)),
  ]) {
    onFileLinkKeydown(ev)
    assert.equal(ev.target.clicks, 0, ev.key)
    assert.equal(ev.prevented, 0, ev.key)
  }
  const none = keyEvent('Enter', null)
  assert.doesNotThrow(() => onFileLinkKeydown(none))
  assert.equal(none.prevented, 0)
})

test('setFileLink marks inline code as a focusable link and clears it again', () => {
  const code = fakeEl()
  setFileLink(code, 'src/a.ts')
  assert.equal(code.classList.contains('file-link'), true)
  assert.equal(code.attrs.get('data-file-path'), 'src/a.ts')
  assert.equal(code.attrs.get('tabindex'), '0')
  assert.equal(code.attrs.get('role'), 'link')
  setFileLink(code, null)
  assert.equal(code.classList.contains('file-link'), false)
  for (const k of ['data-file-path', 'tabindex', 'role']) assert.equal(code.attrs.has(k), false, k)
})

const libSrc = readFileSync(new URL('../fileLinks.ts', import.meta.url), 'utf8')
const fnBody = (src, name) => {
  const start = src.indexOf(`export function ${name}(`)
  assert.ok(start >= 0, name)
  const next = src.indexOf('\nexport ', start + 1)
  return src.slice(start, next < 0 ? undefined : next)
}

test('bare paths StreamLog links are focusable; the shared decorateFileLinks stays click-only', () => {
  assert.match(fnBody(libSrc, 'linkPlainPaths'), /markFileLinkFocusable\(link\)/)
  assert.doesNotMatch(fnBody(libSrc, 'decorateFileLinks'), /markFileLinkFocusable/)
})

const sfc = (rel) => readFileSync(new URL(`../../components/${rel}`, import.meta.url), 'utf8')
const templateOf = (vue) => vue.slice(vue.indexOf('<template>'), vue.lastIndexOf('</template>')).replace(/<!--[\s\S]*?-->/g, '')
const vue = sfc('StreamLog.vue')
const script = vue.slice(0, vue.indexOf('<template>'))
// The log and its tool cards (Bash and Edit, then every other tool).
const templates = ['StreamLog.vue', 'sessions/StreamBashEditCard.vue', 'sessions/StreamToolEntry.vue'].map((rel) => templateOf(sfc(rel)))

/** Opening / closing tags of the template, read with quoted attribute values intact. */
function tags(src) {
  const out = []
  for (let i = src.indexOf('<'); i >= 0; i = src.indexOf('<', i + 1)) {
    if (!/[a-zA-Z/]/.test(src[i + 1] ?? '')) continue
    let quote = null
    let j = i + 1
    for (; j < src.length; j++) {
      const c = src[j]
      if (quote) { if (c === quote) quote = null } else if (c === '"' || c === "'") quote = c
      else if (c === '>') break
    }
    out.push(src.slice(i, j + 1))
  }
  return out
}

test('StreamLog: path controls are real buttons, never nested in another button', () => {
  const all = templates.flatMap((template) => tags(template))
  for (const tag of all.filter((t) => t.includes('role="button"'))) {
    assert.match(tag, /tabindex=/, tag)
  }
  const openers = all.filter((t) => t.includes(`emit('open-file', fileTarget(entry.input)!)`) || t.includes(`emit('open-file', part.path!)`))
  assert.equal(openers.length, 3)
  for (const tag of openers) {
    assert.match(tag, /^<button\s/, tag)
    assert.match(tag, /type="button"/, tag)
  }
  for (const template of templates) {
    let depth = 0
    let max = 0
    for (const tag of tags(template)) {
      if (/^<button[\s>]/.test(tag) && !tag.endsWith('/>')) max = Math.max(max, ++depth)
      else if (tag.startsWith('</button')) depth--
    }
    assert.equal(depth, 0)
    assert.ok(max <= 1, `button nesting depth ${max}`)
  }
})

test('tool cards: every open/close toggle tells screen readers whether it is open', () => {
  // templates[0] is StreamLog itself; its own toggles are out of scope here.
  const toggles = templates.slice(1).flatMap((template) => tags(template)).filter((t) => t.includes(`emit('toggle')`))
  assert.equal(toggles.length, 10)
  // `!!` because `open` is optional and Vue drops an undefined attribute.
  for (const tag of toggles) assert.match(tag, /:aria-expanded="!!open"/, tag)
})

test('StreamLog: prose containers listen for Enter once, from mounted', () => {
  const links = readFileSync(new URL('../../composables/useStreamLogLinks.ts', import.meta.url), 'utf8')
  const directive = links.slice(links.indexOf('const vFileLinks'), links.indexOf('function linkFiles'))
  const mounted = directive.split('\n').find((l) => l.includes('mounted:')) ?? ''
  const updated = directive.split('\n').find((l) => l.includes('updated:')) ?? ''
  assert.match(mounted, /listenFileLinkKeys\(el\)/)
  assert.doesNotMatch(updated, /listenFileLinkKeys|addEventListener/)
  assert.doesNotMatch(script, /function setFileLink/)
  assert.doesNotMatch(links, /function setFileLink/)
})

test('main.css gives a focused file link a visible ring', () => {
  const css = readFileSync(new URL('../../assets/main.css', import.meta.url), 'utf8')
  assert.match(css, /\.file-link:focus-visible\s*\{[^}]*outline:/)
})
