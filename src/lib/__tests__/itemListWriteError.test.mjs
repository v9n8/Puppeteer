// Regular note detail: a failed rename or delete (the store rolls it back and sets
// `error`) shows a readable toast and clears `error`, instead of leaving the
// raw string in the sidebar's load-error banner. A failed delete keeps the note
// selected. Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/itemListWriteError.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const PANE = new URL('../../components/items/RegularNoteDetail.vue', import.meta.url)
const src = readFileSync(PANE, 'utf8')

const fnBody = (head) => {
  const m = src.match(new RegExp(`${head} \\{([\\s\\S]*?)\\n\\}`))
  assert.ok(m, `${head} not found`)
  return m[1]
}

test('the write-error helper toasts with an item key and clears the store error', () => {
  const body = fnBody(String.raw`function toastWriteError\(key: 'item\.saveFailed' \| 'item\.deleteFailed'\): boolean`)
  assert.match(body, /toastError\(notes\.failure, \{ fallback: t\(key, \{ error: notes\.error \}\) \}\)/)
  assert.match(body, /notes\.error = null/)
})

test('rename clears the error first and toasts a failure', () => {
  const body = fnBody(String.raw`async function commitRename\(title: string\)`)
  assert.match(body, /notes\.error = null[\s\S]*await notes\.update\([\s\S]*if \(toastWriteError\('item\.saveFailed'\)\) return/)
})

test('delete toasts a failure before handing the selection on', () => {
  const body = fnBody(String.raw`async function remove\(\)`)
  assert.match(body, /notes\.error = null[\s\S]*await notes\.remove\(it\.id\)\s*\n\s*removing = false\n(\s*\/\/[^\n]*\n)*\s*if \(toastWriteError\('item\.deleteFailed'\)\) return\n\s*emit\('removed', next\)/)
})
