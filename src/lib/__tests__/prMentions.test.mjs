// Unit tests for lib/prMentions.ts (`#` PR mentions in the composer).
// Run: node --test src/lib/__tests__/prMentions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  prMentionAt, mergeCachedPrs, matchPrMentions, prToken, findPrRefs, isForeignAccount,
  prReferenceBlock, prReferenceBlocks, mentionPopupView, usableCachedPrs, PR_MENTION_LIMIT,
} from '../prMentions.ts'

const pr = (owner, repo, number, extra = {}) => ({
  account_id: 'acc-1', account_label: 'work', owner, repo, number, title: `PR ${number}`,
  html_url: `https://github.com/${owner}/${repo}/pull/${number}`, updated_at: '2026-12-01T00:00:00Z', ...extra,
})
const at = (text) => prMentionAt(text, text.length)
const nums = (list) => list.map((p) => p.number)
const project = { github_account_id: 'acc-1', github_account_ids: ['acc-1', 'acc-2'] }

test('prMentionAt: `#` after a space with text before it on the line opens the popup', () => {
  assert.deepEqual(at('xem #'), { start: 4, query: '' })
  assert.deepEqual(at('see #12'), { start: 4, query: '12' })
  assert.deepEqual(at('see\t#ab'), { start: 4, query: 'ab' })
  assert.deepEqual(at('line one\nand #7'), { start: 13, query: '7' })
  assert.deepEqual(at('x #repo#12'), { start: 2, query: 'repo#12' })
  // the caret in the middle of the text: only the part before it counts
  assert.deepEqual(prMentionAt('see #12 more', 7), { start: 4, query: '12' })
})

test('prMentionAt: headings, start of text / line, `abc#`, `owner/repo#12` and `##` stay text', () => {
  for (const text of ['#', '#12', '# h', '  # h', '\t#', 'a\n#', 'a\n  #', 'abc#', 'see owner/repo#12', 'x ##', 'x ##1', 'see #12 ']) {
    assert.equal(at(text), null, JSON.stringify(text))
  }
})

test('mergeCachedPrs: de-duplicates case-insensitively (review list first) and sorts newest first', () => {
  const inbox = [pr('O', 'R', 1, { updated_at: '2026-12-01T00:00:00Z', title: 'inbox' }), pr('a', 'b', 2, { updated_at: '2026-12-03T00:00:00Z' })]
  const mine = [pr('o', 'r', 1, { updated_at: '2026-12-05T00:00:00Z', title: 'mine' }), pr('c', 'd', 3, { updated_at: '2026-12-02T00:00:00+07:00' })]
  const merged = mergeCachedPrs(inbox, mine)
  assert.deepEqual(nums(merged), [2, 3, 1])
  assert.equal(merged.find((p) => p.number === 1).title, 'inbox')
})

test('matchPrMentions: digits match the number start, the exact number first', () => {
  const prs = [pr('o', 'r', 120), pr('o', 'r', 12), pr('o', 'r', 3), pr('o', 'r', 512)]
  assert.deepEqual(nums(matchPrMentions(prs, '12')), [12, 120])
  assert.deepEqual(nums(matchPrMentions(prs, '9')), [])
})

test('matchPrMentions: text matches owner/repo or the title; `repo#12` both', () => {
  const prs = [pr('acme', 'web', 12, { title: 'Fix Login' }), pr('acme', 'api', 12), pr('acme', 'web', 7)]
  assert.deepEqual(matchPrMentions(prs, 'LOGIN').map(prToken), ['acme/web#12'])
  assert.deepEqual(matchPrMentions(prs, 'acme/w').map(prToken), ['acme/web#12', 'acme/web#7'])
  assert.deepEqual(matchPrMentions(prs, 'web#1').map(prToken), ['acme/web#12'])
  assert.deepEqual(matchPrMentions(prs, 'api#').map(prToken), ['acme/api#12'])
})

test('matchPrMentions: an empty query lists the first rows, at most the limit', () => {
  const prs = Array.from({ length: 30 }, (_, i) => pr('o', 'r', i + 1))
  assert.equal(PR_MENTION_LIMIT, 20)
  assert.deepEqual(nums(matchPrMentions(prs, '')), nums(prs.slice(0, 20)))
  assert.equal(matchPrMentions(prs, '1').length, 11)
})

test('prToken is owner/repo#N', () => {
  assert.equal(prToken(pr('acme', 'web.app', 42)), 'acme/web.app#42')
})

test('findPrRefs: cached tokens once, first-seen order, punctuation outside, unknown ignored', () => {
  const prs = [pr('acme', 'web', 12), pr('acme', 'api', 3)]
  const text = 'see acme/api#3, then (acme/web#12). Again Acme/Web#12 and acme/web#99 or x/y#1 or acme/web#12abc'
  assert.deepEqual(findPrRefs(text, prs).map(prToken), ['acme/api#3', 'acme/web#12'])
  assert.deepEqual(findPrRefs('no refs here', prs), [])
  assert.deepEqual(findPrRefs('acme/web#12', []), [])
  assert.deepEqual(findPrRefs('xacme/web#12', prs), [])
})

test('isForeignAccount: default, enabled list, none set', () => {
  assert.equal(isForeignAccount('acc-1', project), false)
  assert.equal(isForeignAccount('acc-2', project), false)
  assert.equal(isForeignAccount('acc-9', project), true)
  assert.equal(isForeignAccount('acc-1', { github_account_id: null, github_account_ids: [] }), true)
  assert.equal(isForeignAccount('acc-1', { github_account_id: 'acc-1', github_account_ids: [] }), false)
  assert.equal(isForeignAccount('acc-1', undefined), true)
})

test('prReferenceBlock: exact text, JSON-escaped title, foreign account note', () => {
  assert.equal(prReferenceBlock([], project), null)
  const own = pr('acme', 'web', 12, { title: 'Fix "login"' })
  const other = pr('ext', 'lib', 5, { account_id: 'acc-9', account_label: 'personal' })
  assert.equal(
    prReferenceBlock([own, other], project),
    'Referenced pull requests:\n'
    + '- PR acme/web#12 "Fix \\"login\\"" <https://github.com/acme/web/pull/12> — read it with `gh pr view 12 -R acme/web` / `gh pr diff 12 -R acme/web`\n'
    + '- PR ext/lib#5 "PR 5" <https://github.com/ext/lib/pull/5> — read it with `gh pr view 5 -R ext/lib` / `gh pr diff 5 -R ext/lib`'
    + ' (GitHub account "personal" is not one of this project\'s accounts: gh here may not be able to read it)',
  )
})

test('prReferenceBlocks: one block for a message with cached tokens, none without', () => {
  const prs = [pr('acme', 'web', 12)]
  assert.deepEqual(prReferenceBlocks('look at #12', prs, project), [])
  const [block, ...rest] = prReferenceBlocks('look at acme/web#12', prs, project)
  assert.deepEqual(rest, [])
  assert.match(block, /^Referenced pull requests:\n- PR acme\/web#12 /)
})

test('mentionPopupView: the `@` popup stays hidden with no rows; the PR popup tells why it is empty', () => {
  assert.equal(mentionPopupView(false, 'at', 3, true, 0), null)
  assert.equal(mentionPopupView(true, 'at', 3, true, 0), 'rows')
  assert.equal(mentionPopupView(true, 'at', 0, true, 0), null)
  assert.equal(mentionPopupView(true, 'at', 0, false, 0), null)
  assert.equal(mentionPopupView(true, 'pr', 2, true, 5), 'rows')
  assert.equal(mentionPopupView(true, 'pr', 0, true, 5), null, 'no match in a filled cache hides it')
  assert.equal(mentionPopupView(true, 'pr', 0, true, 0), 'empty')
  assert.equal(mentionPopupView(true, 'pr', 0, false, 0), 'off')
  assert.equal(mentionPopupView(false, 'pr', 0, false, 0), null)
})

test('usableCachedPrs: PR Reviews off hides lists loaded before — no rows, no chips, no block', () => {
  const inbox = [pr('acme', 'web', 12)]
  const mine = [pr('acme', 'api', 3)]
  assert.deepEqual(usableCachedPrs(true, inbox, mine).map(prToken), ['acme/web#12', 'acme/api#3'])
  const off = usableCachedPrs(false, inbox, mine)
  assert.deepEqual(off, [])
  assert.deepEqual(matchPrMentions(off, ''), [])
  assert.deepEqual(findPrRefs('see acme/web#12', off), [])
  assert.deepEqual(prReferenceBlocks('see acme/web#12', off, project), [])
  assert.equal(mentionPopupView(true, 'pr', 0, false, off.length), 'off')
})
