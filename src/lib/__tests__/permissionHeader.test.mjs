// RT-21 (#4), UX-129: the permission window's header wiring (the rules are in
// permissionImpact.test.mjs and brokerCommand.test.mjs).
// Run: node --test src/lib/__tests__/permissionHeader.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')

test('header: a purpose title, explanations behind icons, then the tool row and who asked', () => {
  const src = read('../../components/PermissionPrompt.vue')
  assert.match(src, /isBroker\.value \? brokerHeadline\(props\.request, props\.purpose, t\) : permissionHeadline\(props\.request, props\.purpose\)/)
  assert.match(src, /brokerReasonText\(props\.request, t, te, \['asAccount'\]\)/)
  const t = src.slice(src.indexOf('<template>'))
  const order = ['{{ headerTitle }}</h2>', '<InfoTip v-if="purposeTip"', '<InfoTip v-if="reasonTip"', '<PermissionToolRow', '<Bot ']
  const at = order.map((s) => t.indexOf(s))
  assert.ok(at.every((i) => i >= 0), JSON.stringify(at))
  assert.deepEqual([...at].sort((a, b) => a - b), at)
  assert.match(t, /<PermissionRequestBody :request="request" \/>/)
})

test('header: the title wraps freely in the window, clamped to 3 lines with a hover title inline', () => {
  const t = read('../../components/PermissionPrompt.vue')
  const h2 = t.slice(t.lastIndexOf('<h2', t.indexOf('{{ headerTitle }}</h2>')), t.indexOf('{{ headerTitle }}</h2>'))
  assert.match(h2, /layout === 'inline' \? 'line-clamp-3' : ''/)
  assert.match(h2, /:title="layout === 'inline' \? headerTitle : undefined"/)
  assert.ok(!/(^|\s)class="[^"]*line-clamp/.test(h2), h2)
})

test('a permission prompt shows its keys on the buttons, not in a hint line', () => {
  const t = read('../../components/PermissionPrompt.vue')
  assert.ok(!t.includes('hintPermission'))
  for (const key of ['>Esc<', '>⇧↵<', '>↵<']) assert.ok(t.includes(key), key)
})

test('Details starts folded and folds again for the next request', () => {
  const src = read('../../components/permission/PermissionImpact.vue')
  assert.match(src, /const open = ref\(false\)/)
  assert.match(src, /watch\(\(\) => props\.request, \(\) => \{ open\.value = false \}\)/)
})
