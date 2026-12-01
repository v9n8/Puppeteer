// Issues Gantt: a failed load always sets the store's `error` (a failed Refresh
// over cached data used to say nothing), the view shows it above cached data,
// and opening the screen loads once (the onMounted call and the watch on the
// selected project both loaded it). Static check: no store / component harness.
// Run: node --test src/lib/__tests__/ganttLoadError.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const STORE = new URL('../../stores/projectIssues.ts', import.meta.url)
const VIEW = new URL('../../views/IssuesGanttView.vue', import.meta.url)

test('projectIssues.refresh sets error on every failure of the active project', () => {
  const src = readFileSync(STORE, 'utf8')
  const fn = src.match(/async function refresh\(projectId: string[^)]*\) \{([\s\S]*?)\n  \}\n/)
  assert.ok(fn, 'refresh not found')
  const caught = fn[1].match(/\} catch \(e\) \{([\s\S]*?)\n    \} finally \{/)
  assert.ok(caught, 'refresh has no catch')
  const active = caught[1].match(/if \(currentProjectId\.value === projectId\) \{([\s\S]*?)\n      \}/)
  assert.ok(active, 'active-project branch not found')
  // `error` is set straight in the branch, not only under `if (!seed)`.
  assert.match(active[1], /^\s*(\/\/[^\n]*\n\s*)*error\.value = String\(e\)/)
})

test('Gantt view shows the error above cached data and loads only from the watch', () => {
  const src = readFileSync(VIEW, 'utf8')
  const mounted = src.match(/onMounted\(async \(\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(mounted, 'onMounted not found')
  assert.doesNotMatch(mounted[1], /store\.refresh\(/)
  const watchSel = src.match(/watch\(selectedProjectId, \(id\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(watchSel, 'watch on selectedProjectId not found')
  assert.match(watchSel[1], /store\.refresh\(id\)/)
  // Error with nothing to show replaces the chart; with a board it sits above it.
  assert.match(src, /<Banner v-else-if="store\.error && !store\.board"/)
  assert.match(src, /<Banner v-if="store\.error" tone="destructive">\s*\{\{ t\('gantt\.refreshFailed'/)
})
