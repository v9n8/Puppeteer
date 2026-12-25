// Remote controller: the Host's run_meta push names its run. A push that lands
// after the user moved to another run, project or a new draft must not change
// the selection on screen, and a new draft starts from the Host's defaults.
// Run: node --test src/lib/__tests__/controllerRunMeta.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRunMetas, emptyRunMeta, mergeRunMeta } from '../../controller/runMetas.ts'

const push = (run_id, fields) => ({ kind: 'run_meta', run_id, engine: null, model: null, permission_mode: null, claude_account_id: null, codex_account_id: null, ...fields })

test('a late push for the previous run stays with that run', () => {
  const metas = createRunMetas()
  metas.put(push('codex-run', { engine: 'codex', model: 'gpt-6.2-sol', codex_account_id: 'cx-1' }))
  metas.put(push('claude-run', { engine: 'claude', model: 'claude-opus-5-5[1m]', claude_account_id: 'ca-2' }))
  // The user is on claude-run; the codex run's reply arrives late.
  metas.put(push('codex-run', { model: 'gpt-6.2-sol' }))
  assert.deepEqual(metas.of('claude-run'), { ...emptyRunMeta(), engine: 'claude', model: 'claude-opus-5-5[1m]', claudeAccountId: 'ca-2' })
  assert.equal(metas.of('codex-run').engine, 'codex')
  assert.deepEqual(metas.of(null), emptyRunMeta())
  assert.deepEqual(metas.of('never-pushed'), emptyRunMeta())
})

test('null keeps a field, an empty string is a real value', () => {
  const prev = { ...emptyRunMeta(), engine: 'claude', claudeAccountId: 'ca-2' }
  assert.deepEqual(mergeRunMeta(prev, push('r', { claude_account_id: '' })), { ...prev, claudeAccountId: '' })
  assert.deepEqual(mergeRunMeta(prev, push('r', {})), prev)
  // The returned copy is not the stored one.
  const metas = createRunMetas()
  metas.put(push('r', { engine: 'codex' }))
  metas.of('r').engine = 'claude'
  assert.equal(metas.of('r').engine, 'codex')
})

test('the store shows only the active run and a new draft clears the picks', () => {
  const read = path => readFileSync(new URL(path, import.meta.url), 'utf8')
  const store = read('../../controller/runStore.ts')
  assert.match(store, /if \(payload\.run_id === state\.activeRunId\) state\.runMeta = /)
  assert.match(store, /function clearActiveRun\(\): void \{[^}]*?state\.activeRunId = null\s*state\.runMeta = emptyRunMeta\(\)/)
  const app = read('../../controller/App.vue')
  const draft = app.slice(app.indexOf('function startNewSession('), app.indexOf('/** Open a run'))
  for (const field of ['engine', 'model', 'permissionMode']) assert.match(draft, new RegExp(`${field}\\.value = ''`))
})
