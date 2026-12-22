// Unit tests for lib/uiErrorLog.ts: the report a UI error becomes before it is
// written to puppeteer.log (clipped message and stack, route without query or
// hash, no other fields) and the limiter that keeps an error loop from flooding
// the log (same error once per 10 s, at most 20 per minute).
// Run: node --test src/lib/__tests__/uiErrorLog.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// uiErrorLog.ts imports a sibling without an extension (Vite style); resolve it
// to `.ts` so Node's type stripping can load it.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const {
  buildUiErrorReport, createUiErrorLimiter, dedupKey, isBenignWindowError, normalizeInfo, routeLabel,
} = await import('../uiErrorLog.ts')

const KEYS = ['boundary', 'component', 'info', 'message', 'route', 'source', 'stack', 'window']

test('a report carries only the allowed fields', () => {
  const err = new Error('boom')
  err.props = { token: 'secret' }
  const r = buildUiErrorReport('vue', err, {
    component: 'RunLogPane', info: 'render function', route: 'project-run', window: 'main', boundary: 'log',
  })
  assert.deepEqual(Object.keys(r).sort(), KEYS)
  assert.equal(r.source, 'vue')
  assert.equal(r.message, 'boom')
  assert.equal(r.component, 'RunLogPane')
  assert.equal(r.info, 'render function')
  assert.equal(r.route, 'project-run')
  assert.equal(r.window, 'main')
  assert.equal(r.boundary, 'log')
  assert.match(r.stack, /boom/)
  assert.doesNotMatch(JSON.stringify(r), /secret/)
})

test('a thrown non-Error has no stack; missing context is null', () => {
  const r = buildUiErrorReport('rejection', 'nope', {})
  assert.deepEqual(r, { source: 'rejection', message: 'nope', stack: null, component: null, info: null, route: null, window: null, boundary: null })
})

test('message is clipped to 1000 chars, stack to 10 lines and 2000 chars', () => {
  const err = new Error('x'.repeat(5000))
  err.stack = Array.from({ length: 30 }, (_, i) => `    at f${i} (${'p'.repeat(150)}.js:1:1)`).join('\n')
  const r = buildUiErrorReport('vue', err, {})
  assert.equal(r.message.length, 1000)
  assert.ok(r.stack.split('\n').length <= 10)
  assert.ok(r.stack.length <= 2000)
  const short = new Error('y')
  short.stack = Array.from({ length: 30 }, (_, i) => `at g${i}`).join('\n')
  assert.equal(buildUiErrorReport('vue', short, {}).stack.split('\n').length, 10)
})

test('route is the name, else the path; never the query or hash', () => {
  assert.equal(routeLabel({ name: 'project-run', path: '/projects/p/run/r', fullPath: '/projects/p/run/r?token=1#x' }), 'project-run')
  assert.equal(routeLabel({ name: undefined, path: '/odd', fullPath: '/odd?q=secret#h' }), '/odd')
  assert.equal(routeLabel({ name: Symbol('s'), path: '/sym' }), '/sym')
  assert.equal(routeLabel(null), null)
})

test('normalizeInfo keeps dev labels and shortens production URLs', () => {
  assert.equal(normalizeInfo('render function'), 'render function')
  assert.equal(normalizeInfo('https://vuejs.org/error-reference/#runtime-1'), 'runtime-1')
  assert.equal(normalizeInfo(''), null)
  assert.equal(normalizeInfo(undefined), null)
})

test('100 identical errors at once: 1 accepted; again after 10 s', () => {
  let now = 0
  const allow = createUiErrorLimiter({ now: () => now })
  const key = dedupKey(buildUiErrorReport('vue', new Error('loop'), { component: 'A', info: 'render function' }))
  let accepted = 0
  for (let i = 0; i < 100; i++) if (allow(key)) accepted++
  assert.equal(accepted, 1)
  now = 9_999
  assert.equal(allow(key), false)
  now = 10_000
  assert.equal(allow(key), true)
})

test('100 distinct errors in 1 s: 20 accepted; the budget refills after 60 s', () => {
  let now = 0
  const allow = createUiErrorLimiter({ now: () => now })
  let accepted = 0
  for (let i = 0; i < 100; i++) {
    now = i * 10
    if (allow(`k${i}`)) accepted++
  }
  assert.equal(accepted, 20)
  now = 60_000
  assert.equal(allow('fresh-1'), true, 'the first accepted entries left the window')
})

test('the dedup key covers source, message, component and info only', () => {
  const a = dedupKey(buildUiErrorReport('vue', new Error('m'), { component: 'A', info: 'i', route: 'r1' }))
  const b = dedupKey(buildUiErrorReport('vue', new Error('m'), { component: 'A', info: 'i', route: 'r2' }))
  const c = dedupKey(buildUiErrorReport('render', new Error('m'), { component: 'A', info: 'i' }))
  assert.equal(a, b)
  assert.notEqual(a, c)
})

test('the limiter forgets old keys once it holds many', () => {
  let now = 0
  const allow = createUiErrorLimiter({ now: () => now, max: 10_000 })
  for (let i = 0; i < 500; i++) allow(`k${i}`)
  now = 20_000
  for (let i = 0; i < 300; i++) assert.equal(allow(`k${i}`), true)
})

test('the ResizeObserver loop notices are benign; other window errors are not', () => {
  assert.equal(isBenignWindowError('ResizeObserver loop completed with undelivered notifications.'), true)
  assert.equal(isBenignWindowError('ResizeObserver loop limit exceeded'), true)
  assert.equal(isBenignWindowError('Uncaught TypeError: x is undefined'), false)
  assert.equal(isBenignWindowError('Script error.'), false)
  assert.equal(isBenignWindowError(''), false)
  assert.equal(isBenignWindowError(undefined), false)
})
