// Guards that removed i18n keys, props and exported types stay gone.
// Static checks only: the repo has no component mount tests.
// Run: node --test src/lib/__tests__/deadCodeRemoved.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join } from 'node:path'

const SRC = new URL('../../', import.meta.url).pathname
const LOCALES = join(SRC, 'i18n/locales')

const KEYS = [
  'calendar.view.previous', 'calendar.view.next', 'controller.browser.search', 'files.viewer.saveChanges',
  'item.filterLinkedTitle', 'mcp.detail.builtin', 'projects.title', 'projects.error',
  'run.conductor', 'run.issue', 'run.fetching', 'run.fetchIssue', 'run.fetchPr', 'run.fetchIssuePr',
  'run.noReposConfigured', 'run.refPlaceholder', 'run.linkedIssuePlaceholder', 'run.fetchWithLinkedIssue',
  'settings.ai.fallbackSonnetAlias', 'settings.model.turnedOff', 'settings.search.section',
  'settings.sessions.nowPrefix', 'settings.sessions.nowStale', 'settings.sessions.nowCaptured',
]

const readJson = (lang, ns) => JSON.parse(readFileSync(join(LOCALES, lang, `${ns}.json`), 'utf8'))
const lookup = (lang, key) => {
  const [ns, ...path] = key.split('.')
  return path.reduce((o, p) => o?.[p], readJson(lang, ns))
}
const flatten = (obj, prefix = '') =>
  Object.entries(obj).flatMap(([k, v]) =>
    v && typeof v === 'object' ? flatten(v, `${prefix}${k}.`) : [`${prefix}${k}`])
const read = (rel) => readFileSync(join(SRC, rel), 'utf8')

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name)
    if (p === LOCALES || p.endsWith('/__tests__')) continue
    if (statSync(p).isDirectory()) walk(p, out)
    else if (/\.(ts|vue|mjs)$/.test(name)) out.push(p)
  }
  return out
}

test('the removed locale keys are gone in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    for (const key of KEYS) assert.equal(lookup(lang, key), undefined, `${lang}: ${key}`)
  }
  for (const ns of new Set(KEYS.map((k) => k.split('.')[0]))) {
    assert.deepEqual(flatten(readJson('en', ns)).sort(), flatten(readJson('vi', ns)).sort(), `${ns}: en/vi key sets`)
  }
})

test('no source quotes a removed key', () => {
  const files = walk(SRC).map((p) => [p, readFileSync(p, 'utf8')])
  for (const key of KEYS) {
    const re = new RegExp(`['"\`]${key.replace(/\./g, '\\.')}['"\`]`)
    for (const [p, text] of files) assert.doesNotMatch(text, re, `${p} quotes ${key}`)
  }
})

test('PermissionPrompt.allowedTools and its sync path are gone', () => {
  for (const f of [
    'components/PermissionPrompt.vue',
    'components/permission/InlinePermissionBlock.vue',
    'views/PermissionWindow.vue',
    'components/PermissionWindowManager.vue',
  ]) assert.doesNotMatch(read(f), /allowedTools|allowed-tools/, f)
  // The store keeps it: standing permission decisions read it.
  assert.match(read('stores/liveRuns.ts'), /allowedTools/)
})

test('unused props and types are gone', () => {
  assert.doesNotMatch(read('components/sessions/DetailActionsMenu.vue'), /showCopyId/)
  for (const p of walk(SRC)) assert.doesNotMatch(readFileSync(p, 'utf8'), /show-copy-id/, p)
  assert.doesNotMatch(read('components/settings/ModelSourceHint.vue'), /accountId/)
  assert.doesNotMatch(read('lib/calendarGrid.ts'), /\bWeekdayKey\b/)
  assert.doesNotMatch(read('lib/mirroredSession.ts'), /\bForkRefusal\b/)
})
