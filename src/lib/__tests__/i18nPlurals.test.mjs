// Singular / plural forms of the en strings that count something with {count}, {n} or {total}, in every namespace.
// Run: node --test src/lib/__tests__/i18nPlurals.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { createI18n } from 'vue-i18n'
import { issueKeys } from '../configHealth.ts'

const dir = (lang) => new URL(`../../i18n/locales/${lang}/`, import.meta.url)
const NAMESPACES = readdirSync(dir('en')).filter((f) => f.endsWith('.json')).map((f) => f.slice(0, -5))
const locale = (lang, ns) => JSON.parse(readFileSync(new URL(`${ns}.json`, dir(lang)), 'utf8'))
const messages = (lang) => Object.fromEntries(NAMESPACES.map((ns) => [ns, locale(lang, ns)]))

function* leaves(node, prefix) {
  for (const [key, value] of Object.entries(node)) {
    const path = `${prefix}.${key}`
    if (value && typeof value === 'object') yield* leaves(value, path)
    else if (typeof value === 'string') yield [path, value]
  }
}

test('counted nouns: singular for 1, plural otherwise (en); vi has one form', () => {
  const i18n = createI18n({ legacy: false, locale: 'en', messages: { en: messages('en'), vi: messages('vi') } })
  const { t } = i18n.global
  // Named count, as the call sites pass it.
  assert.equal(t('streamLog.turns', { count: 1 }), '1 turn')
  assert.equal(t('streamLog.turns', { count: 2 }), '2 turns')
  assert.equal(t('projectDetail.health.repos', { count: 1 }), 'Connected to 1 repository')
  assert.equal(t('projectDetail.health.repos', { count: 2 }), 'Connected to 2 repositories')
  assert.equal(t('files.tree.toastImported', { count: 1 }), 'Added 1 item')
  assert.equal(t('files.tree.toastImported', { count: 2 }), 'Added 2 items')
  assert.equal(t('run.turnStatus.background', { count: 1 }), 'waiting on 1 background task:')
  assert.equal(t('run.turnStatus.background', { count: 2 }), 'waiting on 2 background tasks:')
  // Backend params are strings: issueKeys turns the count into a number so the form is picked.
  const issue = (count) => ({
    message_key: 'configHealth.issue.cloud_project_unbound', check: 'cloud_project_unbound',
    entity: { kind: 'project', id: 'p1', label: 'Docs' }, params: { provider: 'aws', count },
  })
  const title = (count) => {
    const k = issueKeys(issue(count), () => true).title
    return t(k.key, k.params)
  }
  assert.equal(title('1'), '1 AWS account on, none is the default')
  assert.equal(title('2'), '2 AWS accounts on, none is the default')
  i18n.global.locale.value = 'vi'
  assert.equal(t('streamLog.turns', { count: 1 }), '1 lượt')
  assert.equal(t('streamLog.turns', { count: 2 }), '2 lượt')
})

test('{n}, {total} and other counts: the plural argument picks the form when the count is not named count / n', () => {
  const i18n = createI18n({ legacy: false, locale: 'en', messages: { en: messages('en'), vi: messages('vi') } })
  const { t } = i18n.global
  // Named numeric n.
  assert.equal(t('board.column.cardCount', { n: 1 }), '1 card')
  assert.equal(t('board.column.cardCount', { n: 2 }), '2 cards')
  assert.equal(t('sessionFlags.project.inUse', { n: 1 }), '1 Session of this project uses it')
  assert.equal(t('sessionFlags.project.inUse', { n: 2 }), '2 Sessions of this project use it')
  // {total} is never read for the form: the call passes it as the plural argument.
  assert.equal(t('stats.sessions.page', { page: 1, pages: 1, total: 1 }, 1), 'Page 1 of 1 · 1 Session')
  assert.equal(t('stats.sessions.page', { page: 1, pages: 1, total: 2 }, 2), 'Page 1 of 1 · 2 Sessions')
  // A formatted count is text: the raw number goes as the plural argument.
  assert.equal(t('storageCleanup.selection.done.trashed', { n: '1' }, 1), '1 Session moved to the Trash.')
  assert.equal(t('storageCleanup.selection.done.trashed', { n: '1,234' }, 1234), '1,234 Sessions moved to the Trash.')
  assert.equal(t('files.viewer.largeInfo', { lines: '1', size: '1 KB' }, 1), '1 line · 1 KB · read-only')
  assert.equal(t('files.viewer.largeInfo', { lines: '2', size: '1 KB' }, 2), '2 lines · 1 KB · read-only')
  const cleaned = (files) => t('storageCleanup.done', { size: '1 KB', files: String(files), errors: 0 }, files)
  assert.equal(cleaned(1), 'Cleaned up 1 KB (1 file).')
  assert.equal(cleaned(2), 'Cleaned up 1 KB (2 files).')
  // Other placeholder names.
  assert.match(t('run.attentionQuiet', { mins: 1 }, 1), /^No activity from the session for 1 minute\. /)
  assert.match(t('run.attentionQuiet', { mins: 2 }, 2), /^No activity from the session for 2 minutes\. /)
  assert.equal(t('prInbox.daysAgo', { n: 1 }), '1 day ago')
  assert.equal(t('prInbox.daysAgo', { n: 2 }), '2 days ago')
  const last = (files) => t('storageCleanup.settings.lastSummary', { when: 'Today', trigger: 'Auto', files: String(files), size: '1 KB' }, files)
  assert.equal(last(1), 'Today · Auto · 1 file, 1 KB')
  assert.equal(last(2), 'Today · Auto · 2 files, 1 KB')
  // Two counts in one text: the first picks the form, the second follows a label.
  assert.equal(t('stats.action.backfilled', { inserted: 1, scanned: 3 }, 1), 'Backfilled 1 record from the run logs (scanned: 3).')
  assert.equal(t('stats.action.backfilled', { inserted: 2, scanned: 1 }, 2), 'Backfilled 2 records from the run logs (scanned: 1).')
  assert.equal(t('stats.action.resetDone', { runs: 1, usage: 4 }, 1), 'Reset done — deleted 1 run; usage records cleared: 4.')
  assert.equal(t('stats.action.resetDone', { runs: 2, usage: 1 }, 2), 'Reset done — deleted 2 runs; usage records cleared: 1.')
  i18n.global.locale.value = 'vi'
  assert.equal(t('board.column.cardCount', { n: 1 }), '1 thẻ')
  assert.equal(t('board.column.cardCount', { n: 2 }), '2 thẻ')
})

// A number that counts something.
const NUM = String.raw`\{(?:count|n|total)\}`
// Places where that number has no noun after it, so one form reads right for any value.
const NO_NOUN = [
  new RegExp(String.raw`(?::\s|·\s|\()${NUM}(?=$|[),.]|\s\()`, 'g'), // after a label: "X: {n}", "X · {n}", "X ({n})"
  new RegExp(String.raw`\{\w+\} ?\/ ?${NUM}|${NUM} ?\/ ?\{\w+\}`, 'g'), // one side of a ratio: "{done}/{total}"
  new RegExp(String.raw`${NUM}(?=[.…]?$)`, 'g'), // ends the text: "Archived {n}"
  new RegExp(String.raw`(?:\bv|#|\b[Tt]urn |\bmessage )${NUM}`, 'g'), // a version, issue or turn number
  new RegExp(String.raw`${NUM} ?(?:min|s|h|d)\b`, 'g'), // a unit symbol: "{n} min", "{n}s", "{n} d"
  new RegExp(String.raw`${NUM} (?:more|running|finished|quiet|maybe|accepted|declined|not answered|selected|failed|kept|protected|new|improved|changed|fixed)(?=$| \()`, 'g'), // "{n} running"
]
const countsNoun = (text) => new RegExp(NUM).test(NO_NOUN.reduce((s, re) => s.replace(re, ''), text))
// Read right for any count although a rule above does not see it. Keyed on the exact text, so a reworded string is checked again.
const SINGLE_FORM_OK = new Map([
  // No noun after the number.
  ['library.materialize.skipped', '{count} needed no change any more.'],
  ['prInbox.unreviewed', '{count} not reviewed'],
  ['projects.autoDetected', '{count} auto-detected'],
  ['windows.sel.skip', '{count} cannot move back, will be skipped'],
  ['projectDetail.health.mcpOk', 'MCP: {count} on'],
  ['misc.activeRuns.popupSummary', '{n} · {w} waiting for you'],
  ['run.quotes.withNotes', '· {n} with notes'],
  ['run.unread.bulkReadN', 'Marked {n} as read'],
  ['run.unread.bulkUnreadN', 'Marked {n} as unread'],
  ['run.bulk.trashedN', 'Moved {n} to the Trash'],
  ['stats.sessions.selectAllMatching', 'Select all {n} matching the filter'],
  // The count is "on/total" or formatted text, so vue-i18n cannot pick a form from it.
  ['projectDetail.model.tabTitle', '{engine}: {count} models in use'],
  ['conductor.result.tokens', '{n} tokens'],
  ['run.turnStatus.tokens', '{n} tokens'],
  // Shown only when total is over the cap of 10, so always plural.
  ['prInbox.bulk.capped', 'Only the first {cap} of {total} eligible PRs are included — run it again for the rest.'],
])

// Keys of one-form strings that count a noun and are not allowed.
const missingPlural = (all, ok) => [...all]
  .filter(([key, text]) => !text.includes('|') && countsNoun(text) && ok.get(key) !== text)
  .map(([key]) => key)
// An entry whose key is gone, whose text changed, or that a rule now covers keeps the list from growing stale.
const staleEntries = (all, ok) => [...ok].filter(([key, text]) => all.get(key) !== text || !countsNoun(text)).map(([key]) => key)

test('every en string that counts a noun has a singular and a plural form', () => {
  const all = new Map(NAMESPACES.flatMap((ns) => [...leaves(locale('en', ns), ns)]))
  assert.deepEqual(missingPlural(all, SINGLE_FORM_OK), [])
  assert.deepEqual(staleEntries(all, SINGLE_FORM_OK), [])
})

test('guard rules: a noun after the count needs a plural form; a changed or rule-covered allow-list entry is stale', () => {
  for (const text of ['Waiting for you · {count}', 'Total: {count}', 'Close ({count})', 'Import ({count}), now', 'Open ({count}) (all)',
    '{done}/{total}', 'Archived {n}', 'Fixed in v{n}', 'Comment on #{n}', 'Turn {n}', 'in {n} min', 'in {n} d ({at})', '{n}s', '{n} running', '+{n} more'])
    assert.ok(!countsNoun(text), text)
  for (const text of ['Blocked: {count} servers', '{count} files', 'Close ({count} windows)', 'Long paste ({count} characters)',
    '{n} running tasks', 'Page {page} of {pages} · {total} Sessions', '{n} more files', '{n} days'])
    assert.ok(countsNoun(text), text)
  const all = new Map([['a.noun', '{n} files'], ['a.label', 'Total: {count}'], ['a.plural', '{count} file | {count} files']])
  assert.deepEqual(missingPlural(all, new Map()), ['a.noun'])
  assert.deepEqual(missingPlural(all, new Map([['a.noun', '{n} files']])), [])
  const ok = new Map([['a.noun', '{n} file(s)'], ['a.plural', '{count} files'], ['a.gone', '{count} files'], ['a.label', 'Total: {count}']])
  assert.deepEqual(staleEntries(all, ok), ['a.noun', 'a.plural', 'a.gone', 'a.label'])
})
