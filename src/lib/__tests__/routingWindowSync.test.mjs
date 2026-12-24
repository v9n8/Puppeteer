// Source checks: Settings › Routing follows the other windows, and Project › Library
// shows the "Model off" badge that Library › Agents shows.
// Run: node --test src/lib/__tests__/routingWindowSync.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(`../../components/${p}`, import.meta.url), 'utf8')

test('Project › Library rows show the model-off badge', () => {
  const src = read('projects/ProjectLibrary.vue')
  assert.match(src, /v-if="row\.item\.model_off"/)
  assert.match(src, /tone="warning"\s+class="shrink-0"\s+:title="t\('library\.modelOffHint'/)
  assert.match(src, /t\('library\.modelOff'\)/)
})

test('Routing settings tell the other windows', () => {
  const src = read('settings/RoutingSettings.vue')
  assert.match(src, /notifyChanged\(\['routing\.auto_update'\]\)/)
  assert.match(src, /@changed="onPolicyWritten"/)
  assert.match(src, /@reverted="onPolicyWritten"/)
  assert.doesNotMatch(src, /tableCard/)
})

test('The routing table reloads on its own', () => {
  const src = read('settings/RoutingPolicyTable.vue')
  assert.match(src, /listen\(ROUTING_UPDATED_EVENT/)
  assert.doesNotMatch(src, /defineExpose/)
})
