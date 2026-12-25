// Unit tests for lib/myPrs.ts (the PR Inbox "My PRs" tab: groups, label keys,
// the tab parser, the CI dot).
// Run: node --test src/lib/__tests__/myPrs.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createI18n } from 'vue-i18n'
import {
  INBOX_TAB_KEY,
  MY_PR_GROUPS,
  groupLabelKey,
  groupMyPrs,
  inboxTabOf,
  isOlderRound,
  myPrCiDot,
  openThreadsShown,
  reviewStateLabelKey,
  readInboxTab,
  reviewStateTone,
  storedInboxTab,
  writeInboxTab,
} from '../myPrs.ts'
import { ciLabelKey, ciTone } from '../prInboxStats.ts'

const pr = (number, group, updated_at) => ({ number, group, updated_at })

test('groupMyPrs orders groups, drops empty ones and sorts newest first', () => {
  assert.deepEqual(MY_PR_GROUPS, ['action', 'ready', 'waiting', 'draft'])
  const items = [
    pr(1, 'draft', '2026-01-01T00:00:00Z'),
    pr(2, 'waiting', '2026-01-02T00:00:00Z'),
    pr(3, 'action', '2026-01-01T00:00:00Z'),
    pr(4, 'waiting', '2026-01-05T00:00:00Z'),
    pr(5, 'action', '2026-01-03T00:00:00Z'),
    pr(6, 'something_new', '2026-01-09T00:00:00Z'),
  ]
  const groups = groupMyPrs(items)
  assert.deepEqual(groups.map(g => g.group), ['action', 'waiting', 'draft'])
  assert.deepEqual(groups.map(g => g.items.map(i => i.number)), [[5, 3], [4, 2], [1]])
  // The input is left as it was.
  assert.deepEqual(items.map(i => i.number), [1, 2, 3, 4, 5, 6])
  assert.deepEqual(groupMyPrs([]), [])
})

test('inboxTabOf reads only "mine" as My PRs', () => {
  assert.equal(inboxTabOf('mine'), 'mine')
  assert.equal(inboxTabOf('review'), 'review')
  // A notification click never opens "All": the backend sends only review / mine.
  assert.equal(inboxTabOf('all'), 'review')
  // A missing or unknown stored value, or an old click payload (none), is the review list.
  for (const raw of [null, undefined, '', 'MINE', ' mine', {}, ['mine'], 1]) {
    assert.equal(inboxTabOf(raw), 'review', String(raw))
  }
})

test('label keys for groups and reviewer states, unknown and toString give null', () => {
  assert.deepEqual(MY_PR_GROUPS.map(groupLabelKey), [
    'prInbox.mine.group.action',
    'prInbox.mine.group.ready',
    'prInbox.mine.group.waiting',
    'prInbox.mine.group.draft',
  ])
  const states = ['approved', 'approved_stale', 'changes_requested', 'commented', 'pending']
  assert.deepEqual(states.map(reviewStateLabelKey), [
    'prInbox.mine.review.approved',
    'prInbox.mine.review.approvedStale',
    'prInbox.mine.review.changesRequested',
    'prInbox.mine.review.commented',
    'prInbox.mine.review.pending',
  ])
  assert.deepEqual(states.map(reviewStateTone), ['success', 'neutral', 'error', 'neutral', 'neutral'])
  for (const odd of ['toString', 'constructor', '__proto__', 'dismissed', '', null, undefined]) {
    assert.equal(groupLabelKey(odd), null, String(odd))
    assert.equal(reviewStateLabelKey(odd), null, String(odd))
    assert.equal(reviewStateTone(odd), null, String(odd))
  }
})

test('open threads show only above zero', () => {
  assert.equal(openThreadsShown(1), true)
  assert.equal(openThreadsShown(12), true)
  for (const n of [0, -1, null, undefined, Number.NaN]) assert.equal(openThreadsShown(n), false, String(n))
})

test('the CI dot reuses the review list\'s tone and label keys', () => {
  for (const state of ['SUCCESS', 'FAILURE', 'ERROR', 'PENDING', 'EXPECTED']) {
    assert.deepEqual(myPrCiDot(state), { tone: ciTone(state), labelKey: ciLabelKey(state) }, state)
  }
  for (const state of [null, undefined, '', 'NEUTRAL', 'toString']) assert.equal(myPrCiDot(state), null, String(state))
})

/** A localStorage stand-in; `broken` throws like a storage the webview refuses. */
function memoryStorage(broken = false) {
  const map = new Map()
  return {
    map,
    getItem(key) {
      if (broken) throw new Error('SecurityError')
      return map.has(key) ? map.get(key) : null
    },
    setItem(key, value) {
      if (broken) throw new Error('QuotaExceededError')
      map.set(key, String(value))
    },
  }
}

test('storedInboxTab: nothing stored is "All", a stored tab is kept, anything else is the review list', () => {
  assert.equal(storedInboxTab(null), 'all')
  assert.equal(storedInboxTab('all'), 'all')
  assert.equal(storedInboxTab('mine'), 'mine')
  assert.equal(storedInboxTab('review'), 'review')
  for (const raw of ['', 'ALL', 'MINE', 'x', undefined]) {
    assert.equal(storedInboxTab(raw), 'review', String(raw))
  }
})

test('the tab is remembered under one key and read back; nothing stored is "All"', () => {
  // The key is what earlier sessions stored: renaming it forgets every user's choice.
  assert.equal(INBOX_TAB_KEY, 'puppeteer.prInbox.tab')
  const storage = memoryStorage()
  const get = () => storage
  assert.equal(readInboxTab(get), 'all')
  writeInboxTab(get, 'all')
  assert.equal(readInboxTab(get), 'all')
  writeInboxTab(get, 'mine')
  assert.deepEqual([...storage.map], [['puppeteer.prInbox.tab', 'mine']])
  assert.equal(readInboxTab(get), 'mine')
  writeInboxTab(get, 'review')
  assert.equal(readInboxTab(get), 'review')
  storage.map.set(INBOX_TAB_KEY, 'MINE')
  assert.equal(readInboxTab(get), 'review')
  // Storage unavailable: no throw, the default tab.
  const broken = memoryStorage(true)
  assert.doesNotThrow(() => writeInboxTab(() => broken, 'mine'))
  assert.equal(readInboxTab(() => broken), 'all')
  // Even reading the global can throw (a webview that refuses storage).
  const refused = () => {
    throw new Error('SecurityError')
  }
  assert.doesNotThrow(() => writeInboxTab(refused, 'mine'))
  assert.equal(readInboxTab(refused), 'all')
})

test('a round older than the one shown is ignored', () => {
  assert.equal(isOlderRound(null, '2026-01-01T00:00:00Z'), false)
  assert.equal(isOlderRound('2026-01-02T00:00:00Z', '2026-01-01T00:00:00Z'), true)
  assert.equal(isOlderRound('2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z'), false)
  assert.equal(isOlderRound('2026-01-02T00:00:00Z', '2026-01-03T00:00:00Z'), false)
})

const locale = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/prInbox.json`, import.meta.url), 'utf8'))

test('My PRs plurals: 1 open thread / 3 open threads, 1 account / 2 accounts (en); vi has one form', () => {
  const i18n = createI18n({ legacy: false, locale: 'en', messages: { en: { prInbox: locale('en') }, vi: { prInbox: locale('vi') } } })
  const { t } = i18n.global
  assert.equal(t('prInbox.mine.threads', { count: 1 }, 1), '1 open thread')
  assert.equal(t('prInbox.mine.threads', { count: 3 }, 3), '3 open threads')
  assert.equal(t('prInbox.mine.partialFailTitle', 1), '1 account failed to load your PRs')
  assert.equal(t('prInbox.mine.partialFailTitle', 2), '2 accounts failed to load your PRs')
  i18n.global.locale.value = 'vi'
  assert.equal(t('prInbox.mine.threads', { count: 3 }, 3), '3 thread chưa xong')
  assert.equal(t('prInbox.mine.partialFailTitle', 2), '2 tài khoản tải PR của bạn thất bại')
})
