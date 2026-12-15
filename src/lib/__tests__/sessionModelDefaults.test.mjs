// The session model menu stars, in every visible engine group, what that engine
// runs without a pick. The catalog fake mirrors stores/modelCatalog.ts
// defaultModel: project override if eligible, else app model if eligible, else first.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { markDefault } from '../defaultMark.ts'
import { launchSelection, pickValue, sessionModelGroups, sessionSelection } from '../sessionSelection.ts'

const opus = 'claude-opus-5-5'
const sol = 'gpt-6.2-sol'
const luna = 'gpt-6-luna'
const labels = { claude: 'Claude', codex: 'Codex' }
const accounts = { claude: 'ca-1', codex: 'cx-a' }
const draft = { id: 'draft', project_id: 'p', status: 'fetched', engine: 'claude' }

function fakeCatalog(lists, { app = { claude: opus, codex: sol }, project = {} } = {}) {
  const ids = (engine, account) => lists[`${engine}:${account}`] ?? []
  return {
    offered: (engine, _c, _p, account) => ids(engine, account).map((value) => ({ value, label: value })),
    defaultModel: (engine, projectId, account) => {
      const eligible = ids(engine, account)
      for (const id of [project[`${projectId}:${engine}`], app[engine]]) if (id && eligible.includes(id)) return id
      return eligible[0] ?? null
    },
  }
}
const lists = { 'claude:ca-1': [opus, 'claude-haiku-5'], 'codex:cx-a': [sol, luna], 'codex:cx-b': [luna] }
const catalog = fakeCatalog(lists)
const menu = (run, picks, cat = catalog, acc = accounts) =>
  sessionModelGroups(sessionSelection(run, picks, 'claude', acc, cat), run, acc, cat, labels)
const starred = (m) => m.filter((o) => o.isDefault).map((o) => o.value)

test('each engine group stars its own default while another model is ticked', () => {
  const picks = { draft: { engine: 'codex', model: sol } }
  const m = menu(draft, picks)
  assert.deepEqual(starred(m), [`claude:${opus}`, `codex:${sol}`])
  const first = m.findIndex((o) => o.value === '__group:codex')
  assert.equal(m.slice(0, first).filter((o) => o.isDefault).length, 1)
  assert.equal(m.slice(first).filter((o) => o.isDefault).length, 1)
  assert.equal(m.find((o) => o.header)?.isDefault, undefined)
})

test('picking another model moves only the tick', () => {
  const picks = { draft: { engine: 'codex', model: luna } }
  const choice = sessionSelection(draft, picks, 'claude', accounts, catalog)
  assert.equal(pickValue(choice.engine, choice.model), `codex:${luna}`)
  assert.deepEqual(starred(menu(draft, picks)), [`claude:${opus}`, `codex:${sol}`])
})

test('a new untouched draft still opens on the launch engine default', () => {
  const choice = sessionSelection(draft, {}, 'claude', accounts, catalog)
  assert.deepEqual([choice.engine, choice.model], ['claude', opus])
  assert.deepEqual(launchSelection(choice), { engineOverride: 'claude', modelOverride: opus, expectedAccountId: 'ca-1' })
})

test('a started session lists its engine only, with its own default starred', () => {
  const started = { ...draft, engine: 'codex', model: luna, started_at: 't' }
  const m = menu(started, {})
  assert.deepEqual(m.filter((o) => o.header).map((o) => o.label), ['Codex'])
  assert.deepEqual(starred(m), [`codex:${sol}`])
  assert.equal(sessionSelection(started, {}, 'claude', accounts, catalog).model, luna)
})

test('a project model overrides the app model for the star', () => {
  const cat = fakeCatalog(lists, { project: { 'p:codex': luna, 'p:claude': 'claude-haiku-5' } })
  assert.deepEqual(starred(menu(draft, {}, cat)), ['claude:claude-haiku-5', `codex:${luna}`])
})

test('a configured model the account lacks falls back and is never listed', () => {
  const cat = fakeCatalog(lists, { app: { claude: 'claude-gone', codex: 'gpt-gone' } })
  const m = menu(draft, {}, cat)
  assert.deepEqual(starred(m), [`claude:${opus}`, `codex:${sol}`])
  assert.ok(!m.some((o) => /gone/.test(o.value)))
})

test('the star follows the session account of each engine', () => {
  assert.deepEqual(starred(menu(draft, {})), [`claude:${opus}`, `codex:${sol}`])
  const own = { ...draft, codex_account_id: 'cx-b' }
  assert.deepEqual(starred(menu(own, {})), [`claude:${opus}`, `codex:${luna}`])
})

test('an engine with nothing eligible has no header, rows or star', () => {
  const cat = fakeCatalog({ 'claude:ca-1': [opus] })
  const m = menu(draft, {}, cat)
  assert.deepEqual(m.filter((o) => o.header).map((o) => o.label), ['Claude'])
  assert.ok(!m.some((o) => o.engine === 'codex'))
  assert.deepEqual(starred(m), [`claude:${opus}`])
  assert.deepEqual(menu(draft, {}, fakeCatalog({})), [])
})

test('the same id under both engines gets one star per group on its own engine', () => {
  const cat = fakeCatalog({ 'claude:ca-1': ['shared', 'x'], 'codex:cx-a': ['shared', 'y'] }, { app: { claude: 'shared', codex: 'shared' } })
  assert.deepEqual(starred(menu(draft, {}, cat)), ['claude:shared', 'codex:shared'])
})

test('markDefault still takes one value', () => {
  const rows = [{ value: '__group:a', header: true }, { value: 'a' }, { value: 'b' }, { value: 'a' }]
  assert.deepEqual(markDefault(rows, 'a').map((o) => !!o.isDefault), [false, true, false, false])
  assert.equal(markDefault(rows, '__group:a').some((o) => o.isDefault), false)
})
