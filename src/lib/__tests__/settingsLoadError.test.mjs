// Settings: when get_settings fails the screen shows an error with Retry
// instead of a form full of made-up defaults, and auto-save never writes those
// defaults over the real settings (nothing is saved before a load succeeded).
// Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/settingsLoadError.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const view = read('../../views/SettingsView.vue')
const template = view.slice(view.indexOf('<template>'))

test('init() catches a failed load into loadError and runs on mount', () => {
  const init = view.match(/async function init\(\) \{([\s\S]*?)\n\}/)
  assert.ok(init, 'init() not found')
  assert.match(init[1], /loadError\.value = null[\s\S]*await load\(\)/)
  assert.match(init[1], /\} catch \(e\) \{\s*loadError\.value = /)
  assert.match(view, /onMounted\(init\)/)
})

test('the form waits for a successful load; the error banner retries', () => {
  const banner = template.match(/<Banner v-else-if="loadError"[^>]*>([\s\S]*?)<\/Banner>/)
  assert.ok(banner, 'error banner on loadError not found')
  assert.match(banner[1], /<template #actions>[\s\S]*@click="init\(\)"[\s\S]*common\.retry/)
  // Skeleton → banner → form, so the form never shows the defaults.
  const skeleton = template.indexOf('<div v-if="loading"')
  assert.ok(skeleton >= 0 && skeleton < banner.index, 'banner must follow the skeleton')
  assert.match(template.slice(banner.index + banner[0].length), /^\s*<div v-else class="max-w-\[832px\]">/)
  // Model reads the same form outside that block.
  assert.match(template, /<div v-if="!loading && !loadError" v-show="activeSection === 'model'"/)
})

test('auto-save stays off until a load succeeded', () => {
  const form = read('../../components/settings/useSettingsForm.ts')
  const persist = form.match(/async function persistChanges\(\) \{([\s\S]*?)\n  \}/)
  assert.ok(persist, 'persistChanges not found')
  assert.match(persist[1], /^\s*if \(!lastSaved\) return/)
  assert.match(form, /watch\(settings, \(\) => \{\s*if \(loading\.value \|\| !lastSaved\) return/)
  // lastSaved is only set once get_settings answered.
  const load = form.match(/async function load\(\) \{([\s\S]*?)\n  \}/)
  assert.ok(load, 'load not found')
  assert.ok(load[1].indexOf("await invoke<AppSettings>('get_settings')") < load[1].indexOf('lastSaved = '))
})
