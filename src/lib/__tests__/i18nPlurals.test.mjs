// Singular / plural forms of the en strings that count something with {count}, in every namespace.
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

// {count} is a number after a label: "X: {count}", "X · {count}", "X ({count})".
const LABEL = /(?::\s|·\s|\()\{count\}(?=$|[),.]|\s\()/
// Read right for any count: no noun after the number, or the count is not a number ("3/5").
// Keyed on the exact text, so a reworded string is checked again.
const SINGLE_FORM_OK = new Map([
  ['library.materialize.apply', 'Convert {count}'],
  ['library.materialize.done', 'Converted {count}.'],
  ['library.materialize.skipped', '{count} needed no change any more.'],
  ['prInbox.unreviewed', '{count} not reviewed'],
  ['projects.autoDetected', '{count} auto-detected'],
  ['streamLog.moreFiles', '+{count} more'],
  ['windows.sel.count', '{count} selected'],
  ['windows.sel.skip', '{count} cannot move back, will be skipped'],
  ['projectDetail.health.mcpOk', 'MCP: {count} on'],
  ['projectDetail.model.tabTitle', '{engine}: {count} models in use'],
])

// Keys of {count} strings with one form that are neither label-style nor allowed.
const missingPlural = (all, ok) => [...all]
  .filter(([key, text]) => text.includes('{count}') && !text.includes('|') && !LABEL.test(text) && ok.get(key) !== text)
  .map(([key]) => key)
// An entry whose key is gone or whose text changed keeps the list from growing stale.
const staleEntries = (all, ok) => [...ok].filter(([key, text]) => all.get(key) !== text).map(([key]) => key)

test('every en {count} string that counts a noun has a singular and a plural form', () => {
  const all = new Map(NAMESPACES.flatMap((ns) => [...leaves(locale('en', ns), ns)]))
  assert.deepEqual(missingPlural(all, SINGLE_FORM_OK), [])
  assert.deepEqual(staleEntries(all, SINGLE_FORM_OK), [])
})

test('guard rules: a noun after the count needs a plural form; a changed allow-list entry is stale', () => {
  for (const text of ['Waiting for you · {count}', 'Total: {count}', 'Close ({count})', 'Import ({count}), now', 'Open ({count}) (all)'])
    assert.ok(LABEL.test(text), text)
  for (const text of ['Blocked: {count} servers', '{count} files', 'Close ({count} windows)', 'Long paste ({count} characters)'])
    assert.ok(!LABEL.test(text), text)
  const all = new Map([['a.noun', '{count} files'], ['a.label', 'Total: {count}'], ['a.plural', '{count} file | {count} files']])
  assert.deepEqual(missingPlural(all, new Map()), ['a.noun'])
  assert.deepEqual(missingPlural(all, new Map([['a.noun', '{count} files']])), [])
  const ok = new Map([['a.noun', '{count} file(s)'], ['a.plural', '{count} files'], ['a.gone', '{count} more'], ['a.label', 'Total: {count}']])
  assert.deepEqual(staleEntries(all, ok), ['a.noun', 'a.plural', 'a.gone'])
})
