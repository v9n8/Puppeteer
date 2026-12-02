// Unit tests for lib/storageCleanup.ts (Stats › Storage cleanup, Settings › Storage).
// Run: node --test src/lib/__tests__/storageCleanup.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { previewRows, formatLast, effectiveDays, isValidDays, formatModified, freedBytes, cleanOutsideCard } from '../storageCleanup.ts'

const cat = (id, files, bytes, kept_items = 0, kept_bytes = 0) => ({ id, items: files, files, bytes, kept_items, kept_bytes })

test('the preview lists the big kinds first and sums them', () => {
  const { rows, files, bytes } = previewRows([cat('app_logs', 1, 1), cat('mystery', 1, 1), cat('trash', 4, 100), cat('worktrees', 0, 0)])
  assert.deepEqual(rows.map((r) => r.id), ['trash', 'worktrees', 'app_logs', 'mystery'])
  assert.deepEqual([files, bytes], [6, 102])
})

test('the last cleanup is read, a broken one is ignored', () => {
  const last = formatLast({ at: '2026-11-23T10:00:00+00:00', trigger: 'auto', files: 3, bytes: 9, errors: 1 })
  assert.equal(last.at.toISOString(), '2026-11-23T10:00:00.000Z')
  assert.deepEqual([last.trigger, last.files, last.bytes, last.errors], ['auto', 3, 9, 1])
  assert.equal(formatLast(null), null)
  assert.equal(formatLast({ at: 'soon', trigger: 'auto', files: 0, bytes: 0, errors: 0 }), null)
})

test('N reads like the backend: 0 or 7–3650, anything else is 30', () => {
  for (const [value, want] of [['', 30], ['abc', 30], ['3', 30], ['0', 0], ['7', 7], [' 90 ', 90], ['3650', 3650], ['5000', 30], ['7.5', 30], [null, 30]]) {
    assert.equal(effectiveDays(value), want, String(value))
  }
  assert.equal(isValidDays('0'), true)
  assert.equal(isValidDays('30'), true)
  assert.equal(isValidDays('3'), false)
  assert.equal(isValidDays(''), false)
  assert.equal(isValidDays('5000'), false)
})

test('a last change reads as local time with seconds, a missing one as a dash', () => {
  const at = new Date(2026, 11, 2, 15, 4, 5)
  assert.equal(formatModified(at.toISOString()), '02/12/2026 15:04:05')
  assert.equal(formatModified(null), '—')
  assert.equal(formatModified(undefined), '—')
  assert.equal(formatModified('soon'), '—')
})

test('Freed: the database what Compact frees, worktrees what Clean now takes, the rest nothing', () => {
  const preview = [cat('trash', 1, 100), cat('worktrees', 2, 30)]
  assert.equal(freedBytes({ id: 'database', freeable_bytes: 4096 }, preview), 4096)
  assert.equal(freedBytes({ id: 'database', freeable_bytes: null }, preview), null)
  assert.equal(freedBytes({ id: 'worktrees' }, preview), 30)
  assert.equal(freedBytes({ id: 'worktrees' }, [cat('trash', 1, 100)]), 0)
  assert.equal(freedBytes({ id: 'worktrees' }, null), null)
  assert.equal(freedBytes({ id: 'account_other' }, preview), null)
  assert.equal(freedBytes({ id: 'codex_accounts' }, preview), null)
})

test('what Clean now takes outside the card leaves the worktrees out', () => {
  assert.equal(cleanOutsideCard([cat('trash', 1, 100), cat('worktrees', 2, 30), cat('app_logs', 1, 5)]), 105)
  assert.equal(cleanOutsideCard([cat('worktrees', 2, 30)]), 0)
  assert.equal(cleanOutsideCard([]), 0)
})
