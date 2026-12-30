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

const previewBlock = template.match(/<template v-if="preview">([\s\S]*?)<\/template>/)?.[1] ?? ''

// Which lines the preview block shows, following Vue's v-if / v-else chain: a `v-else` belongs to the
// `<p>` right before it, so a line put between a `v-if` and its `v-else` takes the `v-else` over.
const shownLines = (preview, block = previewBlock) => {
  const shown = []
  let chain = null // null: no open chain; otherwise whether a branch of it was taken
  for (const [, attrs, body] of block.matchAll(/<p\b([^>]*)>([\s\S]*?)<\/p>/g)) {
    // Checked first: `\bv-else\b` below would also match it.
    assert.doesNotMatch(attrs, /\bv-else-if\b/, 'v-else-if is not modelled: extend the walker')
    const key = body.match(/t\('run\.rewind\.(\w+)'/)?.[1]
    const cond = attrs.match(/v-if="([^"]*)"/)?.[1]
    const isElse = /\bv-else\b/.test(attrs)
    if (cond !== undefined) {
      chain = !!new Function('preview', `return (${cond})`)(preview)
      if (chain) shown.push(key)
    } else if (isElse) {
      assert.notEqual(chain, null, 'a v-else follows a v-if')
      if (!chain) shown.push(key)
      chain = null
    } else {
      chain = null
      shown.push(key)
    }
  }
  return shown
}

test('the dialog shows the cannot line only when the conversation cannot go back', () => {
  const base = { conversation_reason: null, fresh: false }
  assert.deepEqual(shownLines({ ...base, conversation: false, conversation_reason: 'not_in_log' }), ['cannot', 'filesKept'])
  assert.deepEqual(shownLines({ ...base, conversation: true }), ['conversation', 'filesKept'])
  assert.deepEqual(shownLines({ ...base, conversation: true, fresh: true }), ['conversation', 'fresh', 'filesKept'])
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

test('the walker refuses a v-else-if it does not model', () => {
  const block = '<p v-if="preview.conversation">a</p><p v-else-if="preview.fresh">b</p>'
  assert.throws(() => shownLines({ conversation: false, fresh: true }, block), /v-else-if/)
})
