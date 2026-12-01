// Quick capture shows "saved" and clears the draft unless `add()` rejects, so a
// failed add_note / add_todo must rethrow instead of only setting `error`.
// Static check: the repo has no Pinia store tests.
// Run: node --test src/lib/__tests__/quickCaptureAddError.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const STORES = {
  notes: new URL('../../stores/notes.ts', import.meta.url),
  todos: new URL('../../stores/todos.ts', import.meta.url),
}

for (const [name, file] of Object.entries(STORES)) {
  test(`${name} store add() rethrows after a failed save`, () => {
    const src = readFileSync(file, 'utf8')
    const add = src.match(/\n  async function add\([\s\S]*?\n  \}\n/)
    assert.ok(add, 'add() not found')
    const caught = add[0].match(/\} catch \(e\) \{([\s\S]*?)\n    \}/)
    assert.ok(caught, 'catch block of add() not found')
    // `error` must be set after the refetch, which clears it.
    assert.match(caught[1], /await fetch\w+\(\)[\s\S]*error\.value = String\(e\)[\s\S]*throw e/)
  })
}
