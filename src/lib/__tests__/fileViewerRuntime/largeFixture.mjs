// Shared fixture of the large-text runtime tests (fileViewerLarge*Runtime.test.mjs):
// a backend that answers `file_index_lines` / `file_read_lines` / `file_search`
// from a file model whose lines are made on demand, replies that can be held
// back (a reply still on its way), and helpers over the mounted viewer. Tail's
// 1 s timer is node:test's mocked setInterval (`tick`).
import { mock } from 'node:test'
import assert from 'node:assert/strict'
import { mount, textOf, settle, hasClass, L } from './harness.mjs'
import { body } from '../codexContextRuntime/dom.mjs'

// The shell's page find also runs on the query; the element tree has no tree
// walker or input selection. A walker that finds nothing is what the page find
// sees in a real browser too: the renderer is under `.search-skip`.
globalThis.NodeFilter ??= { SHOW_ELEMENT: 1, SHOW_TEXT: 4, FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3 }
document.createTreeWalker ??= () => ({ nextNode: () => null })
Object.getPrototypeOf(body).select ??= function select() {}

export const MIB = 2 ** 20
// Each test takes about a second; a hang (a broken renderer) fails fast instead of at the harness's 120 s.
export const TL = { timeout: 30_000 }

/** A large file the fixture backend serves: `count` lines, `at(i, encoding)` makes line i. */
export function bigFile({ count = 3_000_000, size = 300 * MIB, at = (i) => ({ text: `line ${i + 1}`, cut: false }), encoding = 'UTF-8' } = {}) {
  return { count, size, at, mtime: 1, built: 1, encoding, detected: encoding, fail: null, matches: null }
}

/** `f[flag]` set: this reply waits for `f.release()`, or fails with `f.reject(err)` (a reply still on its way). Flags: holdNext (read / search), holdIndex. */
function held(f, reply, flag = 'holdNext') {
  if (!f[flag]) return reply
  f[flag] = false
  return new Promise((resolve, reject) => {
    f.release = () => resolve(reply)
    f.reject = reject
  })
}

/** Mount the viewer on `path`; `models` maps every other large path the test opens to its bigFile(). */
export function largeMount(path, file, models = {}, props = {}) {
  const all = { [path]: file, ...models }
  const files = Object.fromEntries(Object.entries(all).map(([p, f]) => [p, { content: '', truncated: true, size: f.size, encoding: f.encoding, detected: f.readDetected ?? f.detected }]))
  const overrides = {
    file_index_lines: (a) => {
      const f = all[a.filePath]
      if (f.fail) throw f.fail
      return held(f, { line_count: f.count, size: f.size, mtime_ms: f.mtime, encoding: a.encoding ?? f.encoding, detected: f.detected, bom: false, built: f.built }, 'holdIndex')
    },
    file_read_lines: (a) => {
      const f = all[a.filePath]
      if (f.readFail) throw f.readFail
      const to = Math.min(f.count, a.from + a.count)
      const lines = []
      for (let i = a.from; i < to; i++) lines.push(f.at(i, a.encoding))
      return held(f, { lines, line_count: f.count, size: f.size })
    },
    file_search: (a) => {
      const f = all[a.filePath]
      return held(f, (typeof f.matches === 'function' ? f.matches(a) : f.matches) ?? { matches: [], capped: false })
    },
  }
  return mount({ path, ...props }, { files, overrides })
}

export const rowTexts = (m) => m.rows().map((r) => textOf(r))
export const rowH = (m) => Number(m.rows()[0].style.height.replace('px', ''))
export const bodyEl = (m) => m.one((n) => hasClass(n, 'overflow-auto') && hasClass(n, 'flex-1'))
export const spacer = (m) => m.one((n) => hasClass(n, 'relative') && n.style?.height !== undefined && n.children.some((c) => c.attrs?.['data-line'] !== undefined))
export const lastRowLine = (m) => Math.max(...m.rows().map((r) => r.attrs['data-line']))
export const tailButton = (m) => m.button(L.tail)
// The element tree drops a false attribute and keeps a true one as ''.
export const tailOn = (m) => tailButton(m).attrs['aria-pressed'] !== undefined
export const indexCalls = (m, path) => m.calls('file_index_lines').filter((c) => !path || c.args.filePath === path)

/** Scroll the viewer body to line `line` (0-based) of a view `rows` high. */
export function scrollToLine(m, dispatch, line, rows = 20) {
  const h = rowH(m)
  Object.assign(bodyEl(m), { scrollTop: line * h, clientHeight: rows * h, scrollHeight: 1e9 })
  dispatch(bodyEl(m), 'scroll')
}

/** The encoding menu's row for `name` ('' = Auto); the menu is teleported to <body>. */
export function menuItem(name) {
  const find = (n) => (n.attrs?.['data-encoding'] === name ? n : n.children.map(find).find(Boolean) ?? null)
  return find(body)
}

export async function chooseEnc(m, name) {
  await m.click(m.button(L.encoding))
  const item = menuItem(name)
  assert.ok(item, `${name} in the menu`)
  await m.click(item)
}

/** Fire Tail's timer `times` times. */
export async function tick(m, times = 1) {
  for (let i = 0; i < times; i++) {
    mock.timers.tick(1000)
    await settle(6)
  }
}

/** Run `fn` with setInterval mocked (Tail's timer). */
export async function withTimers(fn) {
  mock.timers.enable({ apis: ['setInterval'] })
  try { await fn() } finally { mock.timers.reset() }
}
