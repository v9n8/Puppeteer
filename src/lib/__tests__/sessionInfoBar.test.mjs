// Unit tests for lib/sessionInfoBar.ts (session info bar counts and context level).
// Run: node --test src/lib/__tests__/sessionInfoBar.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { connectionSummary, linkSummary, contextLevel } from '../sessionInfoBar.ts'

test('connectionSummary counts every group and lists only the non-empty ones', () => {
  const s = connectionSummary({ git: 2, servers: 1, aws: 1, azure: 0 })
  assert.equal(s.total, 4)
  assert.deepEqual(s.parts, [
    { kind: 'git', count: 2 },
    { kind: 'servers', count: 1 },
    { kind: 'aws', count: 1 },
  ])
})

test('connectionSummary of nothing has total 0 (no button)', () => {
  const s = connectionSummary({ git: 0, servers: 0, aws: 0, azure: 0 })
  assert.equal(s.total, 0)
  assert.deepEqual(s.parts, [])
})

test('linkSummary: two notes', () => {
  const s = linkSummary({ notes: 2 }, { notes: true })
  assert.equal(s.total, 2)
  assert.deepEqual(s.parts, [{ kind: 'notes', count: 2 }])
})

test('linkSummary with Notes off neither lists nor counts them', () => {
  const s = linkSummary({ notes: 3 }, { notes: false })
  assert.equal(s.total, 0)
  assert.deepEqual(s.parts, [])
})

test('contextLevel switches at the warn percent and at 100', () => {
  assert.equal(contextLevel(41), 'ok')
  assert.equal(contextLevel(79), 'ok')
  assert.equal(contextLevel(80), 'warn')
  assert.equal(contextLevel(99), 'warn')
  assert.equal(contextLevel(100), 'over')
  assert.equal(contextLevel(70, 60), 'warn')
})
