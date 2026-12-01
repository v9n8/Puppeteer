// Tasks: a saved project filter whose project was removed falls back to all
// projects instead of showing an empty board, and only once the projects are
// loaded. Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/tasksFilterRemovedProject.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const VIEW = new URL('../../views/TasksView.vue', import.meta.url)

test('TasksView resets a project filter that is not in the loaded projects', () => {
  const src = readFileSync(VIEW, 'utf8')
  const w = src.match(/watch\(\s*\(\) => projects\.projects,([\s\S]*?)\{ immediate: true \},?\s*\)/)
  assert.ok(w, 'watch on projects.projects (immediate) not found')
  const body = w[1]
  assert.match(body, /list\.length/, 'an empty (not loaded) list must not reset the filter')
  assert.match(body, /FILTER_NONE/, '"without project" is not a project id')
  assert.match(body, /!list\.some\(\(p\) => p\.id === id\)/)
  assert.match(body, /filter\.projectId = ''/)
})
