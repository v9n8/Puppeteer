// Stats chart text follows the theme: axis / legend colours come from the CSS
// tokens and the size from the app's text scale, and the view re-reads them
// when `<html>` changes. Run: node --test src/lib/__tests__/chartTheme.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const VARS = {
  '--muted-foreground': '240 5.9% 33.3%',
  '--border': '240 9.1% 82.7%',
  '--warning': '18.8 83.7% 31.4%',
}
const fakeRead = (name) => VARS[name] ?? ''
// Imported lazily so the source checks below still run (and fail on their own
// assertion) before the module exists.
const load = () => import('../chartTheme.ts')

test('colours are the theme tokens as hsl(), size is 13px at scale 1', async () => {
  const { chartTheme } = await load()
  const t = chartTheme(fakeRead, 1)
  assert.equal(t.tick, 'hsl(240 5.9% 33.3%)')
  assert.equal(t.warning, 'hsl(18.8 83.7% 31.4%)')
  assert.match(t.grid, /^hsl\(240 9\.1% 82\.7% \/ 0?\.\d+\)$/)
  assert.equal(t.fontSize, 13)
})

test('size follows the app text scale; empty or invalid scale → 13px', async () => {
  const { chartTheme } = await load()
  assert.equal(Math.round(chartTheme(fakeRead, 1.3846).fontSize), 18)
  for (const bad of ['', Number.NaN, 0, -1]) {
    assert.equal(chartTheme(fakeRead, bad).fontSize, 13, `scale ${String(bad)}`)
  }
})

test('sameChartTheme compares every field', async () => {
  const { chartTheme, sameChartTheme } = await load()
  const a = chartTheme(fakeRead, 1)
  assert.equal(sameChartTheme(a, { ...a }), true)
  for (const key of ['tick', 'grid', 'warning']) {
    assert.equal(sameChartTheme(a, { ...a, [key]: 'hsl(0 0% 0%)' }), false, key)
  }
  assert.equal(sameChartTheme(a, { ...a, fontSize: 14 }), false, 'fontSize')
})

test('StatsView reads chart text from useChartTheme, not fixed colours / sizes', () => {
  const src = readFileSync(new URL('../../views/StatsView.vue', import.meta.url), 'utf8')
  assert.ok(!src.includes('rgba(148,148,160'), 'fixed tick colour is gone')
  assert.ok(!src.includes('rgba(127,127,127'), 'fixed grid colour is gone')
  assert.doesNotMatch(src, /font:\s*\{\s*size:\s*1[01]\s*\}/, 'no fixed 10 / 11 px chart font')
  assert.match(src, /useChartTheme\(\)/)
  assert.match(src, /const dailyChartOptions = computed\(/)
  assert.match(src, /const doughnutOptions = computed\(/)
})

test('useChartTheme watches <html> class / data-theme / style and disconnects on unmount', () => {
  const src = readFileSync(new URL('../../composables/useChartTheme.ts', import.meta.url), 'utf8')
  assert.match(src, /attributeFilter: \['class', 'data-theme', 'style'\]/)
  assert.match(src, /onBeforeUnmount\(\(\) => observer\?\.disconnect\(\)\)/)
})
