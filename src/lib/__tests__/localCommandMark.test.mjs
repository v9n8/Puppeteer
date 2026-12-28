// Source checks for components/sessions/LocalCommandMark.vue: one line of
// output keeps the slim centred mark; two or more lines are a left-aligned
// mono block at log width that folds at 8 lines and copies its text.
// Run: node --test src/lib/__tests__/localCommandMark.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))
const src = read('../../components/sessions/LocalCommandMark.vue')

test('one line of output keeps the slim mark', () => {
  assert.match(src, /v-if="stdout && !isBlock"/)
  assert.match(src, /whitespace-pre-wrap break-all text-2xs font-mono text-muted-foreground(?!\/)/)
  assert.match(src, /:class="\{ 'line-clamp-3': !expanded \}"/)
})

test('two or more lines are a left-aligned bordered mono block that breaks only long lines', () => {
  assert.match(src, /v-if="isBlock"/)
  assert.match(src, /class="relative w-full self-stretch rounded-md border border-border bg-muted\/40 /)
  assert.match(src, /whitespace-pre-wrap \[overflow-wrap:anywhere\][^"]*font-mono text-xs text-foreground\/75/)
})

test('the block folds at 8 lines with a toggle and copies its text', () => {
  assert.match(src, /const FOLD_LINES = 8\b/)
  assert.match(src, /v-if="foldable"/)
  assert.match(src, /:aria-expanded="expanded"/)
  assert.match(src, /t\('streamLog\.hideOutput'\) : t\('streamLog\.showOutput'\)/)
  assert.match(src, /navigator\.clipboard\.writeText\(/)
  assert.match(src, /t\('common\.copied'\) : t\('common\.copy'\)/)
  assert.match(src, /t\('common\.copyFailed'\)/)
})

test('the strings it uses exist in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const log = json(`../../i18n/locales/${lang}/streamLog.json`)
    const common = json(`../../i18n/locales/${lang}/common.json`)
    for (const k of ['showOutput', 'hideOutput']) assert.ok(log[k], `${lang}.streamLog.${k}`)
    for (const k of ['copy', 'copied', 'copyFailed']) assert.ok(common[k], `${lang}.common.${k}`)
  }
})
