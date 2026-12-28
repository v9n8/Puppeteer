// Unit tests for lib/trashKinds.ts (the kinds of the Trash besides sessions and projects).
// Run: node --test src/lib/__tests__/trashKinds.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { TRASH_COMMANDS, TRASH_KINDS, TRASH_KIND_LABEL_KEY, TRASH_KIND_TAB } from '../trashKinds.ts'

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
