// Unit tests for lib/serverProjects.ts (a server's "Attach to Project" list).
// Run: node --test src/lib/__tests__/serverProjects.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { attachableProjects } from '../serverProjects.ts'

const all = [
  { id: 'a', name: 'Puppeteer', path: '/Users/me/repos/puppeteer' },
  { id: 'b', name: 'Shop API', path: '/Users/me/work/shop-api' },
  { id: 'c', name: 'Docs', path: '/Users/me/work/docs-site' },
]
const ids = (list) => list.map((p) => p.id)

test('attached Projects are left out, the rest keep list order', () => {
  assert.deepEqual(ids(attachableProjects(all, [{ id: 'b' }], '')), ['a', 'c'])
})

test('nothing attached offers every Project; everything attached offers none', () => {
  assert.deepEqual(ids(attachableProjects(all, [], '')), ['a', 'b', 'c'])
  assert.deepEqual(ids(attachableProjects(all, all, '')), [])
  assert.deepEqual(attachableProjects([], [{ id: 'a' }], 'x'), [])
})

test('the search matches the name or the path, case-insensitive, every term', () => {
  assert.deepEqual(ids(attachableProjects(all, [], 'SHOP')), ['b'])
  assert.deepEqual(ids(attachableProjects(all, [], 'work')), ['b', 'c'])
  assert.deepEqual(ids(attachableProjects(all, [], 'work docs')), ['c'])
  assert.deepEqual(ids(attachableProjects(all, [{ id: 'c' }], 'docs')), [])
  assert.deepEqual(ids(attachableProjects(all, [], 'nothing')), [])
  assert.deepEqual(ids(attachableProjects(all, [], '   ')), ['a', 'b', 'c'])
})

test('duplicate or unknown attached ids do no harm', () => {
  assert.deepEqual(ids(attachableProjects(all, [{ id: 'a' }, { id: 'a' }, { id: 'zz' }], '')), ['b', 'c'])
})

test('the inputs are not changed', () => {
  const attached = [{ id: 'a' }]
  const before = JSON.stringify([all, attached])
  attachableProjects(all, attached, 'shop')
  assert.equal(JSON.stringify([all, attached]), before)
})
