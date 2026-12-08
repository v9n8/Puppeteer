// Unit tests for lib/notesScope.ts: the scope of the Notes screen read from its
// address, what the features allow, where old Secret notes links go, and what the
// screen writes back into its address.
// Run: node --test src/lib/__tests__/notesScope.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  LEGACY_SECRET_NOTES_PATH, allowedScope, notesAddress, parseNotesQuery, scopeOptions, secretNotesRedirect,
} from '../notesScope.ts'
import { notesPath } from '../screenRoutes.ts'

const BOTH = { notesOn: true, vaultOn: true }
const NO_VAULT = { notesOn: true, vaultOn: false }
const VAULT_ONLY = { notesOn: false, vaultOn: true }

test('no scope, an unknown one, all and secret; project and id are kept', () => {
  const at = (scope) => parseNotesQuery({ ...(scope === undefined ? {} : { scope }), project: 'P', id: 'X' }, BOTH)
  assert.deepEqual(at(undefined), { scope: 'regular', projectId: 'P', id: 'X' })
  assert.deepEqual(at('foo'), { scope: 'regular', projectId: 'P', id: 'X' })
  assert.deepEqual(at('all'), { scope: 'all', projectId: 'P', id: 'X' })
  assert.deepEqual(at('secret'), { scope: 'secret', projectId: 'P', id: 'X' })
  assert.deepEqual(at('regular'), { scope: 'regular', projectId: 'P', id: 'X' })
  assert.deepEqual(parseNotesQuery({}, BOTH), { scope: 'regular', projectId: null, id: null })
})

test('router query shapes: arrays take the first value, empty strings are missing', () => {
  assert.deepEqual(parseNotesQuery({ scope: ['secret', 'all'], project: '', id: ['n1'] }, BOTH), {
    scope: 'secret', projectId: null, id: 'n1',
  })
  assert.equal(parseNotesQuery({ scope: 5 }, BOTH).scope, 'regular')
})

test('vault off: every scope is Regular and there is no switch', () => {
  for (const scope of ['all', 'secret', 'regular']) {
    assert.equal(parseNotesQuery({ scope }, NO_VAULT).scope, 'regular', scope)
    assert.equal(allowedScope(scope, NO_VAULT), 'regular', scope)
  }
  assert.deepEqual(scopeOptions(NO_VAULT), [])
})

test('notes off, vault on: Secret only, no switch', () => {
  for (const scope of ['all', 'secret', 'regular']) {
    assert.equal(parseNotesQuery({ scope }, VAULT_ONLY).scope, 'secret', scope)
  }
  assert.deepEqual(scopeOptions(VAULT_ONLY), [])
})

test('both on: the switch offers Regular, All, Secret in that order', () => {
  assert.deepEqual(scopeOptions(BOTH), ['regular', 'all', 'secret'])
  for (const scope of ['regular', 'all', 'secret']) assert.equal(allowedScope(scope, BOTH), scope)
})

test('old /secret-notes links land on scope Secret with project and id', () => {
  assert.equal(LEGACY_SECRET_NOTES_PATH, '/secret-notes')
  assert.equal(secretNotesRedirect({ project: 'P', id: 'X' }), '/notes?scope=secret&project=P&id=X')
  assert.equal(secretNotesRedirect({ id: 'X' }), '/notes?scope=secret&id=X')
  assert.equal(secretNotesRedirect({}), '/notes?scope=secret')
})

test('the redirect reads back as the same place', () => {
  const url = new URL(secretNotesRedirect({ project: 'P', id: 'X' }), 'http://x')
  assert.deepEqual(parseNotesQuery(Object.fromEntries(url.searchParams), BOTH), { scope: 'secret', projectId: 'P', id: 'X' })
})

test('the address keeps the project in every scope and the note in Regular only', () => {
  const at = (scope, projectId, id) => notesPath(notesAddress(scope, { projectId, id }))
  assert.equal(at('regular', 'P', 'n1'), '/notes?project=P&id=n1')
  assert.equal(at('all', 'P', 'n1'), '/notes?scope=all&project=P')
  assert.equal(at('secret', 'P', 'X'), '/notes?scope=secret&project=P')
  assert.equal(at('secret', '__none__', null), '/notes?scope=secret&project=__none__')
  assert.equal(at('regular', '', null), '/notes')
  assert.deepEqual(notesAddress('secret', { projectId: '', id: 'X' }), { scope: 'secret', projectId: null, id: null })
})

test('an old secret link written back keeps its project, never the note id', () => {
  const url = new URL(secretNotesRedirect({ project: 'P', id: 'X' }), 'http://x')
  const loc = parseNotesQuery(Object.fromEntries(url.searchParams), BOTH)
  assert.equal(notesPath(notesAddress(loc.scope, loc)), '/notes?scope=secret&project=P')
})
