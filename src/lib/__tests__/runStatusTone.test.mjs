// AF-53: a run status has one colour everywhere, taken from the semantic theme
// tokens (running = info, done = success, …) instead of raw Tailwind palette classes.
// Run: node --test src/lib/__tests__/runStatusTone.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import { readFileSync } from 'node:fs'
import { runStatusBgClass, runStatusTextClass, runStatusTone } from '../runStatusTone.ts'

// sessionLinks.ts imports `@/lib/...` (Vite alias): stub the Tauri bridge, map
// the rest to `src/*.ts` so Node's type stripping can load it.
const SRC = new URL('../../', import.meta.url).href
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        if (spec === '@/lib/tauri') return { url: 'data:text/javascript,export const invoke = async () => null', shortCircuit: true }
        if (spec.startsWith('@/')) return next(${JSON.stringify(SRC)} + spec.slice(2) + '.ts', ctx)
        return next(spec, ctx)
      }`),
)
const { runStatusDot } = await import('../sessionLinks.ts')

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

const CASES = [
  ['running', 'info'],
  // The phone controller's raw names for running / failed.
  ['streaming', 'info'],
  ['error', 'destructive'],
  ['done', 'success'],
  ['failed', 'destructive'],
  ['cancelled', 'warning'],
  ['fetched', 'tag-violet'],
  ['', 'muted-foreground'],
  ['weird', 'muted-foreground'],
  ['constructor', 'muted-foreground'],
]

test('each run status maps to its semantic tone and full text / bg classes', () => {
  for (const [status, tone] of CASES) {
    assert.equal(runStatusTone(status), tone, `tone of ${JSON.stringify(status)}`)
    assert.equal(runStatusTextClass(status), `text-${tone}`, `text class of ${JSON.stringify(status)}`)
    assert.equal(runStatusBgClass(status), `bg-${tone}`, `bg class of ${JSON.stringify(status)}`)
  }
})

test('a linked session dot: pulsing info when running, the tone bg when ended, a ring for a session draft', () => {
  assert.equal(runStatusDot('running', 'session'), 'bg-info animate-pulse')
  assert.equal(runStatusDot('done', 'session'), 'bg-success')
  assert.equal(runStatusDot('failed', 'issue'), 'bg-destructive')
  assert.equal(runStatusDot('cancelled', 'pr'), 'bg-warning')
  // As StatusBadge: only a session's `fetched` is a neutral draft; a fetched issue / PR is violet.
  assert.equal(runStatusDot('fetched', 'session'), 'border border-muted-foreground/60')
  assert.equal(runStatusDot('fetched', 'issue'), 'bg-tag-violet')
  assert.equal(runStatusDot('fetched', 'pr'), 'bg-tag-violet')
  assert.equal(runStatusDot('weird', 'issue'), 'border border-muted-foreground/60')
})

test('LinkedSessionsMenu passes the run type to the dot', () => {
  const src = read('components/sessions/LinkedSessionsMenu.vue')
  assert.match(src, /runStatusDot\(link\.status, link\.runType\)/)
  assert.match(src, /runStatusDot\(c\.status, c\.runType\)/)
})

test('the class names are written out in full so Tailwind generates them', () => {
  const src = read('lib/runStatusTone.ts')
  for (const [, tone] of CASES) {
    assert.ok(src.includes(`'text-${tone}'`), `literal 'text-${tone}'`)
    assert.ok(src.includes(`'bg-${tone}'`), `literal 'bg-${tone}'`)
  }
})

test('run status and success / diff marks use theme tokens, not raw palette colours', () => {
  const RAW = /(text|bg|border)-(emerald|green|red|amber|yellow|blue|sky|violet|fuchsia)-\d/
  for (const path of [
    'lib/runDisplay.ts',
    'lib/sessionLinks.ts',
    'components/ui/ToastHost.vue',
    'components/sessions/TurnStatusBar.vue',
    'components/files/TextCompareView.vue',
    'components/sessions/SubagentLateMark.vue',
    'components/sessions/RunLogPane.vue',
    'components/prInbox/PrInboxCard.vue',
  ]) {
    assert.doesNotMatch(read(path), RAW, `${path} has no raw palette colour`)
  }
})

test('every run-status surface reads the shared table', () => {
  const display = read('lib/runDisplay.ts')
  assert.match(display, /from '\.\/runStatusTone\.ts'/)
  assert.match(display, /runStatusTextClass\(/)
  assert.match(display, /runStatusBgClass\(/)
  const links = read('lib/sessionLinks.ts')
  assert.match(links, /from '@\/lib\/runStatusTone'/)
  assert.match(links, /runStatusBgClass\(/)
  assert.match(read('components/running/RunningSessionsTab.vue'), /run: 'text-info'/)
})
