// The Rewind dialog says when the agent will start a new session without the earlier messages
// (`preview_rewind` returns `fresh`): one line, shown only when the conversation can go back and
// the preview is fresh, its text in en and vi. Source checks on the template, the store type and
// the locale files.
// Run: node --test src/lib/__tests__/rewindFresh.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
// Comments removed, so a commented-out line cannot satisfy a check.
const strip = (s) =>
  s
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
const json = (rel) => JSON.parse(read(rel))

const dialog = strip(read('../../components/sessions/RewindDialog.vue'))
const template = dialog.slice(dialog.indexOf('<template>'))
const store = strip(read('../../stores/runs.ts'))

test('the dialog shows the fresh line only when the conversation goes back to a new session', () => {
  const uses = template.split("t('run.rewind.fresh')").length - 1
  assert.equal(uses, 1, 'one fresh line')
  const line = template.match(/<p v-if="preview\.conversation && preview\.fresh"[^>]*>\s*\{\{ t\('run\.rewind\.fresh'\) \}\}\s*<\/p>/)
  assert.ok(line, template)
  assert.ok(template.includes(`<p v-if="preview.conversation">{{ t('run.rewind.conversation') }}</p>`))
})

test('the fresh line has a text in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const text = json(`../../i18n/locales/${lang}/run.json`).rewind?.fresh
    assert.equal(typeof text, 'string', lang)
    assert.ok(text.trim().length > 0, lang)
  }
})

test('the preview type carries fresh', () => {
  const body = (store.match(/export interface RewindPreview \{([\s\S]*?)\n\}/) ?? [])[1] ?? ''
  assert.match(body, /\n\s*fresh: boolean\n/)
})
