// A Modal opened over a Drawer (a confirm in Calendar) takes Escape; the Drawer
// behind it must not close on the same key (CA-44). Static check: the repo has
// no component-mount tests.
// Run: node --test src/lib/__tests__/drawerEscape.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const DRAWER = new URL('../../components/ui/Drawer.vue', import.meta.url)

test('Drawer leaves Escape to an open Modal', () => {
  const src = readFileSync(DRAWER, 'utf8')
  assert.match(src, /import \{[^}]*\bhasOpenModal\b[^}]*\} from '@\/lib\/modalStack'/)
  const onKey = src.match(/function onKey\(e: KeyboardEvent\) \{([\s\S]*?)\n\}/)
  assert.ok(onKey, 'onKey not found')
  assert.match(onKey[1], /'Escape'[\s\S]*!hasOpenModal\(\)[\s\S]*close\(\)/)
})
