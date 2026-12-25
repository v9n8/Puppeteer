// Unit tests for lib/trashKinds.ts (the kinds of the Trash besides sessions and projects).
// Run: node --test src/lib/__tests__/trashKinds.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { TRASH_COMMANDS, TRASH_KINDS, TRASH_KIND_LABEL_KEY, TRASH_KIND_TAB, purgeAllKinds } from '../trashKinds.ts'

const read = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8')
const messages = (lang) => JSON.parse(read(`src/i18n/locales/${lang}/trash.json`))

test('the kinds are the backend ones, in its order', () => {
  assert.deepEqual(TRASH_KINDS, [
    'note', 'thread', 'schedule', 'mcp_server', 'vps_server', 'response_style', 'session_flag', 'repo',
  ])
  const rust = read('src-tauri/src/trash_kinds/mod.rs')
  for (const kind of TRASH_KINDS) {
    const variant = kind.replace(/(^|_)(\w)/g, (_, __, c) => c.toUpperCase())
    assert.match(rust, new RegExp(`TrashKind::${variant} =>`), kind)
  }
})

test('the command names are the backend ones', () => {
  assert.deepEqual(TRASH_COMMANDS, {
    list: 'list_trash_items',
    restore: 'restore_item',
    purge: 'purge_item',
    purgeKind: 'purge_trash_kind',
  })
  const handlers = read('src-tauri/src/handlers.rs')
  for (const name of Object.values(TRASH_COMMANDS)) assert.match(handlers, new RegExp(`^\\s+${name},$`, 'm'), name)
})

test('each kind opens its tab: notes, threads, schedules, the rest config', () => {
  assert.deepEqual(TRASH_KIND_TAB, {
    note: 'notes',
    thread: 'threads',
    schedule: 'schedules',
    mcp_server: 'config',
    vps_server: 'config',
    response_style: 'config',
    session_flag: 'config',
    repo: 'config',
  })
})

test('each kind has a label in both languages', () => {
  for (const kind of TRASH_KINDS) {
    const key = TRASH_KIND_LABEL_KEY[kind]
    assert.equal(key, `trash.kind.${kind}`)
    for (const lang of ['en', 'vi']) assert.ok(messages(lang).kind?.[kind], `${lang} ${key}`)
  }
})

/** An invoke that records its calls and answers from `answers[kind]` (an Error rejects). */
function fakeInvoke(answers) {
  const calls = []
  const invoke = async (cmd, args) => {
    calls.push([cmd, args])
    const answer = answers[args.kind] ?? { count: 0, leftovers: [], errors: [] }
    if (answer instanceof Error) throw answer
    return answer
  }
  return { calls, invoke }
}

test('purgeAllKinds purges every kind once, in order, and sums what came back', async () => {
  const { calls, invoke } = fakeInvoke({
    note: { count: 2, leftovers: [], errors: [] },
    thread: { count: 1, leftovers: ['/data/slack_threads/t1'], errors: [] },
    repo: { count: 3, leftovers: ['/x'], errors: [] },
  })
  const result = await purgeAllKinds(invoke)
  assert.deepEqual(calls, TRASH_KINDS.map((kind) => ['purge_trash_kind', { kind }]))
  assert.deepEqual(result, { count: 6, leftovers: ['/data/slack_threads/t1', '/x'], failures: [] })
})

test('a failing kind is reported and the later kinds still run', async () => {
  const { calls, invoke } = fakeInvoke({
    schedule: new Error('database is locked'),
    repo: { count: 1, leftovers: [], errors: [] },
  })
  const result = await purgeAllKinds(invoke)
  assert.equal(calls.length, 8)
  assert.deepEqual(result, {
    count: 1,
    leftovers: [],
    failures: [{ kind: 'schedule', error: 'Error: database is locked' }],
  })
})

test('items a kind could not purge are failures; what it did purge still counts', async () => {
  const { invoke } = fakeInvoke({
    thread: { count: 1, leftovers: ['/data/slack_threads/t1'], errors: ['database is locked'] },
  })
  const result = await purgeAllKinds(invoke)
  assert.deepEqual(result, {
    count: 1,
    leftovers: ['/data/slack_threads/t1'],
    failures: [{ kind: 'thread', error: 'database is locked' }],
  })
})
