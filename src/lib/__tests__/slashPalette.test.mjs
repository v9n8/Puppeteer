// Unit tests for lib/slashPalette.ts (the composer's `/` palette: which commands
// match, when a `/` at the caret opens it, and what a pick writes).
// Run: node --test src/lib/__tests__/slashPalette.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { matchSlashCommands, slashQueryAt, insertSlashCommand, pickSlashCommand } from '../slashPalette.ts'

// ── matchSlashCommands ──────────────────────────────────────────────────────

test('empty query returns every command in input order, no cap', () => {
  const all = Array.from({ length: 100 }, (_, i) => `cmd-${i}`)
  const got = matchSlashCommands(all, '')
  assert.deepEqual(got, all)
  assert.notEqual(got, all, 'returns a copy, not the input array')
})

test('prefix ranks before a segment start, which ranks before contains; misses are hidden', () => {
  assert.deepEqual(
    matchSlashCommands(['cuba', 'g-ba', 'abc', 'ba', 'deploy-ba-x'], 'ba'),
    ['ba', 'g-ba', 'deploy-ba-x', 'cuba'],
  )
})

test('a segment after _ or : ranks like one after -', () => {
  assert.deepEqual(matchSlashCommands(['xba', 'foo_bar', 'pl:bar', 'bar'], 'bar'), ['bar', 'foo_bar', 'pl:bar'])
  assert.deepEqual(matchSlashCommands(['zbarz', 'foo_bar'], 'bar'), ['foo_bar', 'zbarz'])
})

test('matching ignores case', () => {
  assert.deepEqual(matchSlashCommands(['G-BA'], 'g-b'), ['G-BA'])
  assert.deepEqual(matchSlashCommands(['G-BA'], 'G-B'), ['G-BA'])
})

test('equal rank keeps input order', () => {
  assert.deepEqual(matchSlashCommands(['x-ba', 'y-ba'], 'ba'), ['x-ba', 'y-ba'])
  assert.deepEqual(matchSlashCommands(['y-ba', 'x-ba'], 'ba'), ['y-ba', 'x-ba'])
  assert.deepEqual(matchSlashCommands(['zbaz', 'ba', 'cuba', 'ba-x'], 'ba'), ['ba', 'ba-x', 'zbaz', 'cuba'])
})

test('a plugin item is found by the part after :', () => {
  assert.deepEqual(matchSlashCommands(['anthropic-skills:docx', 'ba'], 'docx'), ['anthropic-skills:docx'])
})

test('a plugin prefix with : lists that plugin\'s items', () => {
  assert.deepEqual(
    matchSlashCommands(['anthropic-skills:docx', 'anthropic-skills:pdf', 'ba'], 'anthropic-skills:'),
    ['anthropic-skills:docx', 'anthropic-skills:pdf'],
  )
})

test('no match returns an empty list', () => {
  assert.deepEqual(matchSlashCommands(['ba'], 'zzz'), [])
})

test('a project item and its g- variant are both found by the short name', () => {
  assert.deepEqual(matchSlashCommands(['branch', 'g-ba', 'commit', 'ba', 'compact'], 'ba'), ['ba', 'g-ba'])
  assert.deepEqual(matchSlashCommands(['branch', 'g-ba', 'ba'], 'g'), ['g-ba'])
})

// ── slashQueryAt ────────────────────────────────────────────────────────────

test('a bare / opens with an empty query', () => {
  assert.equal(slashQueryAt('/', 1), '')
})

test('the token up to the caret is the query', () => {
  assert.equal(slashQueryAt('/ba', 3), 'ba')
  assert.equal(slashQueryAt('/comp', 5), 'comp')
})

test(': is accepted in the token', () => {
  assert.equal(slashQueryAt('/anthropic-skills:', 18), 'anthropic-skills:')
})

test('text after the caret is allowed', () => {
  assert.equal(slashQueryAt('/g-b phân tích', 4), 'g-b')
  assert.equal(slashQueryAt('/phân tích issue #12', 1), '')
})

test('a / not at the start of the composer gives no query', () => {
  assert.equal(slashQueryAt('abc\n/xyz', 5), null)
})

test('a leading space gives no query', () => {
  assert.equal(slashQueryAt(' /abc', 2), null)
})

test('whitespace between / and the caret gives no query', () => {
  assert.equal(slashQueryAt('/g-b foo', 8), null)
})

test('caret 0 gives no query', () => {
  assert.equal(slashQueryAt('/abc', 0), null)
})

// ── insertSlashCommand ──────────────────────────────────────────────────────

test('nothing after the caret: just the command', () => {
  assert.deepEqual(insertSlashCommand('/comp', 5, 'compact'), { text: '/compact', caret: 8 })
})

test('a rest without leading space gets one space', () => {
  assert.deepEqual(insertSlashCommand('/g-bphân', 4, 'g-ba'), { text: '/g-ba phân', caret: 6 })
})

test('a rest with a leading space gets no second space', () => {
  assert.deepEqual(insertSlashCommand('/g-b phân tích', 4, 'g-ba'), { text: '/g-ba phân tích', caret: 5 })
})

test('a caret inside the token replaces only the text before it', () => {
  assert.deepEqual(insertSlashCommand('/g-ba phân', 4, 'g-ba'), { text: '/g-ba a phân', caret: 6 })
})

test('a command typed in front of an existing prompt keeps the prompt', () => {
  assert.deepEqual(
    insertSlashCommand('/g-bphân tích issue #12', 4, 'g-ba'),
    { text: '/g-ba phân tích issue #12', caret: 6 },
  )
})

// ── pickSlashCommand ────────────────────────────────────────────────────────

test('a pick at the caret the list was built for inserts the command', () => {
  assert.deepEqual(pickSlashCommand('/g-b phân', 4, 'g-b', 'g-ba'), { text: '/g-ba phân', caret: 5 })
})

test('a pick after Home moved the caret to the start inserts nothing', () => {
  assert.equal(pickSlashCommand('/g-b', 0, 'g-b', 'g-ba'), null)
})

test('a pick after the caret moved back inside the token inserts nothing', () => {
  assert.equal(pickSlashCommand('/g-b', 2, 'g-b', 'g-ba'), null)
})

test('a pick after the caret moved past a space inserts nothing', () => {
  assert.equal(pickSlashCommand('/g-b phân', 9, 'g-b', 'g-ba'), null)
})
