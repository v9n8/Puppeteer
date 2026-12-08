// Unit tests for lib/windowNames.ts (names in the menu-bar / tray window list).
// Run: node --test src/lib/__tests__/windowNames.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { HIDDEN_WINDOW_LABELS, clip, windowNameFor } from '../windowNames.ts'

const locale = (lang, ns) =>
  JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/${ns}.json`, import.meta.url), 'utf8'))

/** A translator over the real locale files: key "ns.a.b" reads src/i18n/locales/<lang>/ns.json → a.b. */
function translator(lang) {
  const files = new Map()
  return (key, named) => {
    const [ns, ...path] = key.split('.')
    if (!files.has(ns)) files.set(ns, locale(lang, ns))
    let node = files.get(ns)
    // A flat key such as "window.title" may itself contain dots, so walk greedily.
    let rest = path.join('.')
    while (typeof node === 'object' && node !== null) {
      if (rest in node) { node = node[rest]; rest = ''; break }
      const i = rest.indexOf('.')
      if (i < 0) break
      node = node[rest.slice(0, i)]
      rest = rest.slice(i + 1)
    }
    assert.equal(typeof node, 'string', `missing i18n key ${key} (${lang})`)
    return node.replace(/\{(\w+)\}/g, (_, k) => String(named?.[k]))
  }
}

const en = translator('en')
const vi = translator('vi')

test('permission window: shows its own kind title', () => {
  assert.equal(windowNameFor('permission-abc', 'Permission', en), 'Permission')
  assert.equal(windowNameFor('permission-abc', 'Question — Fix login', en), 'Question — Fix login')
})

test('permission window: creation placeholder falls back to the localized kind title', () => {
  assert.equal(windowNameFor('permission-abc', 'Puppeteer', en), 'Permission')
  assert.equal(windowNameFor('permission-abc', 'Puppeteer', vi), 'Xin quyền')
  assert.equal(windowNameFor('permission-abc', '  ', en), 'Permission')
})

test('permission window: a remote one gets the remote suffix', () => {
  assert.equal(windowNameFor('remote-permission-abc', 'Question', en), 'Question (remote)')
  assert.equal(windowNameFor('remote-permission-abc', 'Puppeteer', en), 'Permission (remote)')
  assert.equal(windowNameFor('remote-permission-abc', 'Question', vi), 'Question (từ xa)')
})

test('hidden windows: only the remote bridge; the stale permission-prompt label is gone', () => {
  assert.ok(HIDDEN_WINDOW_LABELS.has('remote-bridge'))
  assert.ok(!HIDDEN_WINDOW_LABELS.has('permission-prompt'))
  assert.equal(HIDDEN_WINDOW_LABELS.size, 1)
})

test('existing names stay the same', () => {
  assert.equal(windowNameFor('main', 'anything', en), 'Puppeteer — Main Window')
  assert.equal(windowNameFor('session-1', 'Puppeteer', en), 'Untitled Session')
  assert.equal(windowNameFor('session-1', 'Fix login', en), 'Fix login')
  assert.equal(windowNameFor('session-1', 'Run — Puppeteer', en), 'Untitled Session')
  assert.equal(windowNameFor('fileviewer-1', 'a.ts', en), 'a.ts')
  assert.equal(windowNameFor('fileviewer-1', 'Puppeteer', en), 'File Viewer')
  assert.equal(windowNameFor('item-create', 'Puppeteer', en), 'New Item')
  // NT-06: one Notes window (label secret-notes), never named after a note's title.
  assert.equal(windowNameFor('secret-notes', 'Notes — Puppeteer', en), 'Notes')
  assert.equal(windowNameFor('secret-notes', 'My secret', en), 'Notes')
  assert.equal(windowNameFor('stats', 'whatever', en), locale('en', 'stats').title)
  assert.equal(windowNameFor('settings', 'Settings › A › B', en), locale('en', 'nav').settings)
  assert.equal(windowNameFor('remote-desktop', '', en), 'Remote Puppeteer')
  assert.equal(windowNameFor('remote-session-1', 'Fix login', en), 'Fix login (remote)')
  assert.equal(windowNameFor('mystery', 'Puppeteer', en), 'mystery')
  assert.equal(windowNameFor('mystery', 'Hello', en), 'Hello')
})

test('clip: shortens long names to 60 characters with an ellipsis', () => {
  assert.equal(clip('short'), 'short')
  assert.equal(clip('x'.repeat(60)), 'x'.repeat(60))
  const out = clip('x'.repeat(80))
  assert.equal(out.length, 60)
  assert.ok(out.endsWith('…'))
})
