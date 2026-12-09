// Unit tests for router/catchAll.ts: an unknown path lands on the home route.
// Run: node --test src/lib/__tests__/routerCatchAll.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRouter, createMemoryHistory } from 'vue-router'
import { CATCH_ALL_ROUTE } from '../../router/catchAll.ts'

const Stub = { render: () => null }
const router = createRouter({
  history: createMemoryHistory(),
  routes: [
    { path: '/', name: 'home', component: Stub },
    { path: '/run/:id', name: 'run', component: Stub },
    CATCH_ALL_ROUTE,
  ],
})

for (const path of ['/tasks', '/gantt', '/focus', '/zzz/x', '/tasks/?a=1#h']) {
  test(`unknown path ${path} redirects to /`, async () => {
    await router.push(path)
    assert.equal(router.currentRoute.value.path, '/')
  })
}

test('a known route with a param never hits the catch-all', async () => {
  await router.push('/run/5')
  assert.equal(router.currentRoute.value.path, '/run/5')
})

test('the catch-all pattern matches any depth', () => {
  assert.equal(CATCH_ALL_ROUTE.path, '/:pathMatch(.*)*')
})

test('the real router registers the catch-all as its last route', () => {
  const src = readFileSync(new URL('../../router/index.ts', import.meta.url), 'utf8')
  assert.match(src, /CATCH_ALL_ROUTE,\n  \],\n\}\)/)
})
