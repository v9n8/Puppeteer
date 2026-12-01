// Removing a project from its Overview closes the project's workspace tab, like
// hiding it does; a failed removal keeps the tab (the close sits after the
// awaited removeProject inside the try). Static check: the repo has no
// component-mount tests.
// Run: node --test src/lib/__tests__/projectOverviewRemoveTab.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const OVERVIEW = new URL('../../components/projects/ProjectOverview.vue', import.meta.url)

test('ProjectOverview closes the tab only after removeProject succeeds', () => {
  const src = readFileSync(OVERVIEW, 'utf8')
  assert.match(src, /import \{ useWorkspaceTabsStore \} from '@\/stores\/workspaceTabs'/)
  const body = src.match(/async function remove\(\) \{([\s\S]*?)\n\}/)
  assert.ok(body, 'remove() not found')
  const tryBlock = body[1].match(/try \{([\s\S]*?)\} catch/)
  assert.ok(tryBlock, 'try block not found in remove()')
  const removed = tryBlock[1].indexOf('await store.removeProject(project.id)')
  const closed = tryBlock[1].indexOf('tabsStore.close(project.id)')
  assert.ok(removed >= 0, 'await store.removeProject(project.id) not found')
  assert.ok(closed > removed, 'tabsStore.close(project.id) must follow removeProject in the try')
})
