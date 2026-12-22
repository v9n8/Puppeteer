// Unit tests for lib/githubMentions.ts (the Mentions screen: order, mute filter,
// badge, the row's action, the warnings split, the empty state), plus static
// checks of the screen's files: no `v-html`, and a nav entry behind its switch.
// Run: node --test src/lib/__tests__/githubMentions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  MISSING_SCOPE_CODE,
  checkKey,
  isStaleRound,
  mentionBadgeCount,
  rowAction,
  showEmpty,
  sortMentions,
  splitErrors,
  visibleMentions,
} from '../githubMentions.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

const row = (key, extra = {}) => ({
  key,
  thread_key: key.split('|')[1] ?? key,
  account_id: key.split('|')[0],
  kind: 'issue',
  mapped: true,
  run_id: null,
  muted: false,
  opened: false,
  mentioned_at: '2026-12-20T10:00:00Z',
  ...extra,
})

test('sortMentions orders newest mention first', () => {
  const rows = [
    row('A|issue:a/b#1', { mentioned_at: '2026-12-19T10:00:00Z' }),
    row('B|pr:a/b#2', { mentioned_at: '2026-12-20T09:00:00Z' }),
    row('A|issue:a/b#3', { mentioned_at: '2026-12-18T23:00:00Z' }),
  ]
  assert.deepEqual(sortMentions(rows).map(r => r.key), ['B|pr:a/b#2', 'A|issue:a/b#1', 'A|issue:a/b#3'])
  // The input is left as it was.
  assert.deepEqual(rows.map(r => r.key), ['A|issue:a/b#1', 'B|pr:a/b#2', 'A|issue:a/b#3'])
})

test('visibleMentions drops muted rows', () => {
  const rows = [row('A|issue:a/b#1', { muted: true }), row('A|issue:a/b#2'), row('B|issue:a/b#1', { muted: true })]
  assert.deepEqual(visibleMentions(rows).map(r => r.key), ['A|issue:a/b#2'])
})

test('mentionBadgeCount counts visible unopened rows', () => {
  const rows = [
    row('A|issue:a/b#1'),
    row('A|issue:a/b#2', { opened: true }),
    row('A|issue:a/b#3', { muted: true }),
    row('B|issue:a/b#1'),
  ]
  assert.equal(mentionBadgeCount(rows), 2)
  assert.equal(mentionBadgeCount([]), 0)
})

test('rowAction gives view, busy, check, unmapped, discussion', () => {
  const busy = new Set(['A|issue:a/b#2'])
  assert.equal(rowAction(row('A|issue:a/b#1', { run_id: 'r1' }), busy), 'view')
  assert.equal(rowAction(row('A|issue:a/b#2'), busy), 'busy')
  assert.equal(rowAction(row('A|issue:a/b#3'), busy), 'check')
  assert.equal(rowAction(row('A|issue:a/b#4', { mapped: false }), busy), 'unmapped')
  assert.equal(rowAction(row('A|discussion:a/b#900', { kind: 'discussion', mapped: true }), busy), 'discussion')
  assert.equal(checkKey(row('A|pr:a/b#5')), 'A|pr:a/b#5')
})

test('splitErrors separates scope warnings from failures', () => {
  const scope = { account_id: 'B', account_label: 'Alt', code: MISSING_SCOPE_CODE, message: 'x' }
  const failed = { account_id: 'C', account_label: 'Zed', code: null, message: 'HTTP 500' }
  assert.equal(MISSING_SCOPE_CODE, 'missing_notifications_scope')
  assert.deepEqual(splitErrors([scope, failed]), { scope: [scope], failed: [failed] })
  assert.deepEqual(splitErrors([]), { scope: [], failed: [] })
})

test('showEmpty hides the empty state behind an error', () => {
  const failed = [{ account_id: 'C', account_label: 'Zed', code: null, message: 'HTTP 500' }]
  assert.equal(showEmpty([], [], null), true)
  assert.equal(showEmpty([row('A|issue:a/b#1', { muted: true })], [], null), true)
  assert.equal(showEmpty([], [], 'Timed out fetching mentions from GitHub'), false)
  assert.equal(showEmpty([], failed, null), false)
  assert.equal(showEmpty([row('A|issue:a/b#1')], [], null), false)
})

test('isStaleRound refuses only a list older than the one shown', () => {
  assert.equal(isStaleRound(null, '2026-12-20T10:00:00Z'), false)
  assert.equal(isStaleRound('2026-12-20T10:00:00Z', '2026-12-20T09:59:59Z'), true)
  assert.equal(isStaleRound('2026-12-20T10:00:00Z', '2026-12-20T10:00:00Z'), false)
  assert.equal(isStaleRound('2026-12-20T10:00:00Z', '2026-12-20T10:05:00Z'), false)
})

test('the Mentions screen renders no HTML from GitHub', () => {
  for (const file of [
    '../../views/GithubMentionsView.vue',
    '../../components/githubMentions/MentionRow.vue',
    '../../components/githubMentions/MentionsDisplayPopover.vue',
  ]) {
    assert.doesNotMatch(read(file), /v-html|innerHTML/, file)
  }
})

test('the Mentions nav entry sits in My work behind its switch', () => {
  const nav = read('../navigation.ts')
  const entry = nav.split('\n').find(l => l.includes("path: '/mentions'"))
  assert.ok(entry, 'no /mentions entry')
  assert.match(entry, /feature: 'code_hosting\.mentions'/)
  assert.match(entry, /group: 'mine'/)
  assert.match(read('../sidebarNav.ts'), /'\/pr-inbox', '\/mentions'/)
})
