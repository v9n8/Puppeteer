// Unit tests for lib/serverActivity.ts (the Activity tab of a server: its `vps_run` log).
// Run: node --test src/lib/__tests__/serverActivity.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  ACTIVITY_PAGE,
  appendPage,
  commandOutcome,
  formatCommandDuration,
  hasMore,
  pageCursor,
  projectLabel,
  sessionTarget,
} from '../serverActivity.ts'

test('commandOutcome: ok, failed with a code, or no exit code at all', () => {
  assert.equal(commandOutcome({ ok: true, exit_code: 0 }), 'ok')
  assert.equal(commandOutcome({ ok: true, exit_code: null }), 'ok')
  assert.equal(commandOutcome({ ok: false, exit_code: 1 }), 'failed')
  assert.equal(commandOutcome({ ok: false, exit_code: 0 }), 'failed')
  assert.equal(commandOutcome({ ok: false, exit_code: null }), 'noExit')
})

test('formatCommandDuration: ms under a second, one decimal of seconds above, per locale', () => {
  assert.equal(formatCommandDuration(0, 'en'), '0 ms')
  assert.equal(formatCommandDuration(850, 'en'), '850 ms')
  assert.equal(formatCommandDuration(999, 'en'), '999 ms')
  assert.equal(formatCommandDuration(1000, 'en'), '1.0 s')
  assert.equal(formatCommandDuration(1234, 'en'), '1.2 s')
  assert.equal(formatCommandDuration(1234, 'vi'), '1,2 s')
  assert.equal(formatCommandDuration(30000, 'en'), '30.0 s')
  for (const bad of [-5, Number.NaN, Number.POSITIVE_INFINITY]) {
    assert.equal(formatCommandDuration(bad, 'en'), '0 ms', String(bad))
  }
})

test('appendPage keeps the order and drops rows already shown', () => {
  const a = { id: 'a' }
  const b = { id: 'b' }
  const c = { id: 'c' }
  assert.deepEqual(appendPage([a, b], [b, c]), [a, b, c])
  assert.deepEqual(appendPage([], [a]), [a])
  assert.deepEqual(appendPage([a], []), [a])
})

test('pageCursor: the time and id of the last row shown, none before the first page', () => {
  const rows = [
    { id: 'b', created_at: '2026-12-01T00:00:02.000Z' },
    { id: 'a', created_at: '2026-12-01T00:00:02.000Z' },
  ]
  assert.deepEqual(pageCursor(rows), { before: '2026-12-01T00:00:02.000Z', beforeId: 'a' })
  assert.equal(pageCursor([]), null)
})

test('hasMore: only a full page can have more', () => {
  assert.equal(ACTIVITY_PAGE, 50)
  assert.equal(hasMore(new Array(50).fill(0)), true)
  assert.equal(hasMore(new Array(49).fill(0)), false)
  assert.equal(hasMore([]), false)
  assert.equal(hasMore([1, 2], 2), true)
})

test('sessionTarget: a run id and its Project id open the Session; a gone Project still links', () => {
  assert.deepEqual(sessionTarget({ project_id: 'p1', run_id: 'r1' }), { projectId: 'p1', runId: 'r1' })
  assert.equal(sessionTarget({ project_id: 'p1', run_id: null }), null)
  assert.equal(sessionTarget({ project_id: null, run_id: 'r1' }), null)
  assert.equal(sessionTarget({ project_id: 'p1', run_id: '' }), null)
  assert.equal(sessionTarget({ project_id: '', run_id: 'r1' }), null)
})

test('projectLabel: the live name, else a dash', () => {
  assert.equal(projectLabel({ project_name: 'Blog' }), 'Blog')
  assert.equal(projectLabel({ project_name: null }), '—')
  assert.equal(projectLabel({ project_name: '' }), '—')
})

test('every Activity string exists in en and vi', () => {
  const read = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/servers.json`, import.meta.url), 'utf8'))
  const keys = ['tabs.activity', ...['title', 'bashNote', 'empty', 'expand', 'collapse', 'ok', 'failed', 'noExit', 'output', 'openSession', 'loadMore', 'loadFailed'].map((k) => `activity.${k}`)]
  for (const lang of ['en', 'vi']) {
    const messages = read(lang)
    for (const key of keys) {
      const value = key.split('.').reduce((node, part) => node?.[part], messages)
      assert.equal(typeof value, 'string', `${lang}: servers.${key}`)
      assert.ok(value.length > 0, `${lang}: servers.${key}`)
    }
  }
})
