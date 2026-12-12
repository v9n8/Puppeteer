import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { launchSelection, sameSelection, sessionSelection } from '../sessionSelection.ts'

const large = 'claude-opus-5-5[1m]'
const small = 'claude-opus-5-5'
const sol = 'gpt-6.2-sol'
const accounts = { claude: 'project-claude', codex: 'codex-login' }
const catalog = {
  defaultModel: (engine, project) => engine === 'codex' ? sol : project === 'p' ? large : small,
  offered: engine => (engine === 'claude' ? [small, large] : [sol]).map(value => ({ value })),
}
const draft = { id: 'draft', project_id: 'p', status: 'fetched', engine: 'codex' }

for (const [engine, model] of [['codex', sol], ['claude', small]]) {
  test(`new draft after ${model} shows and dispatches the project selection`, () => {
    const picks = { previous: { engine, model } }
    const resolve = row => sessionSelection(row, picks, 'claude', accounts, catalog)
    const previous = resolve({ ...draft, id: 'previous' })
    assert.deepEqual(launchSelection(previous), { engineOverride: engine, modelOverride: model, expectedAccountId: accounts[engine] })
    const fresh = resolve(draft)
    assert.deepEqual(fresh, { runId: 'draft', projectId: 'p', engine: 'claude', accountId: 'project-claude', model: large, locked: false, ready: true })
    assert.deepEqual(launchSelection(fresh), { engineOverride: 'claude', modelOverride: large, expectedAccountId: 'project-claude' })
    assert.deepEqual(resolve({ ...draft, id: 'previous' }), previous)
    assert.equal(sameSelection(previous, fresh), false)
  })
}

test('ordinary creation does not pass the open draft choice to the store', () => {
  const read = name => readFileSync(new URL(name, import.meta.url), 'utf8')
  assert.match(read('../../components/sessions/useRunComposer.ts'), /async function handleNewSession\(\) \{\s*await createSessionWithEngine\(\)/)
  for (const path of ['useProjectSwitcher', 'useMainWindowEvents']) {
    assert.match(read(`../../composables/${path}.ts`), /createSessionRun\(projectId\)/)
  }
  assert.match(read('../../components/sessions/useRunSession.ts'), /registerMenuAction\('file.newSession',[\s\S]*?handleNewSession\(\)/)
})

test('untouched drafts follow changed defaults and a late restore cannot dispatch a different tuple', () => {
  const prev = sessionSelection(draft, {}, 'claude', accounts, catalog)
  const inherited = sessionSelection(draft, {}, 'codex', accounts, catalog)
  assert.equal(inherited.model, sol)
  assert.equal(sameSelection(prev, inherited), false)
  const moved = sessionSelection({ ...draft, project_id: 'second' }, {}, 'claude', { ...accounts, claude: null }, catalog)
  assert.equal(moved.model, small)
  assert.equal(launchSelection(moved).expectedAccountId, '')
  assert.equal(sameSelection(prev, moved), false)
  const changed = sessionSelection({ ...draft, claude_account_id: 'other' }, {}, 'claude', accounts, catalog)
  assert.equal(sameSelection(prev, changed), false)
  assert.equal(sameSelection(prev, null), false)
})
