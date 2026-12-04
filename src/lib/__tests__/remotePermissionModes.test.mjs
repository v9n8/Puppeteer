// Unit tests for lib/remotePermissionModes.ts: a paired device (phone / web
// Controller, remote desktop) is never offered the modes the Host refuses for a
// run it starts or resumes (Bypass permissions, Don't ask).
// Run: node --test src/lib/__tests__/remotePermissionModes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  REMOTE_REFUSED_PERMISSION_MODES,
  isRemoteRefusedMode,
  remotePermissionChoices,
  remotePermissionModeOptions,
} from '../remotePermissionModes.ts'

const read = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8')
const t = (key) => key
const values = (options) => options.map((o) => o.value)
const choices = (pick, hostDefault) => remotePermissionChoices(t, pick, hostDefault, 'Default')

test('the refused modes are the ones the Host refuses', () => {
  assert.deepEqual([...REMOTE_REFUSED_PERMISSION_MODES], ['bypassPermissions', 'dontAsk'])
  const rust = read('src-tauri/src/remote/permission_ceiling.rs')
  assert.match(rust, /const REFUSED: &\[&str\] = &\["bypassPermissions", "dontAsk"\];/)
  for (const mode of ['bypassPermissions', 'dontAsk', ' dontAsk ']) assert.equal(isRemoteRefusedMode(mode), true, mode)
  for (const mode of ['auto', 'default', 'acceptEdits', 'plan', '', null, undefined]) {
    assert.equal(isRemoteRefusedMode(mode), false, String(mode))
  }
})

test('the remote menu keeps Claude\'s order without the refused modes', () => {
  assert.deepEqual(values(remotePermissionModeOptions(t)), ['auto', 'default', 'acceptEdits', 'plan'])
})

test('an allowed Host default is starred, with no Default row', () => {
  const c = choices('', 'auto')
  assert.deepEqual(values(c.options), ['auto', 'default', 'acceptEdits', 'plan'])
  assert.equal(c.options.find((o) => o.isDefault)?.value, 'auto')
  assert.equal(c.shown, 'auto')
  assert.equal(c.blocked, false)
})

test('a refused Host default gets no row and blocks a turn with no pick', () => {
  for (const hostDefault of ['bypassPermissions', 'dontAsk']) {
    const c = choices('', hostDefault)
    assert.deepEqual(values(c.options), ['auto', 'default', 'acceptEdits', 'plan'], hostDefault)
    assert.equal(c.options.some((o) => o.isDefault), false)
    assert.equal(c.shown, '')
    assert.equal(c.blocked, true)
    // Picking an allowed mode unblocks it.
    assert.equal(choices('plan', hostDefault).blocked, false)
  }
})

test('a refused pick (mirrored from the desktop) is not listed and blocks', () => {
  const c = choices('bypassPermissions', 'auto')
  assert.equal(values(c.options).includes('bypassPermissions'), false)
  assert.equal(c.shown, 'bypassPermissions')
  assert.equal(c.blocked, true)
  assert.equal(choices('plan', 'auto').blocked, false)
  assert.equal(choices('plan', 'auto').shown, 'plan')
})

test('an older Host that sends no default keeps the Default row', () => {
  const c = choices('', '')
  assert.deepEqual(values(c.options), ['', 'auto', 'default', 'acceptEdits', 'plan'])
  assert.equal(c.options[0].label, 'Default')
  assert.equal(c.blocked, false)
})

test('Don\'t ask is never listed', () => {
  for (const [pick, hostDefault] of [['', 'auto'], ['dontAsk', 'auto'], ['', 'dontAsk'], ['', '']]) {
    assert.equal(values(choices(pick, hostDefault).options).includes('dontAsk'), false)
  }
})

// ── Wiring (Vue files: checked in the source) ──

test('the phone picker lists only the allowed modes and says when the mode is host-only', () => {
  const composer = read('src/controller/components/SessionComposer.vue')
  assert.match(composer, /remotePermissionChoices\(/)
  assert.doesNotMatch(composer, /permissionModeOptions\(/)
  assert.match(composer, /v-if="permissionChoices\.blocked"[^>]*>\s*\{\{ t\('controller\.composer\.permDesktopOnly'\) \}\}/)
})

test('the phone stops echoing a refused mode and explains a refusal', () => {
  const app = read('src/controller/App.vue')
  const push = app.slice(app.indexOf('function pushMeta(): void {'))
  assert.match(push.slice(0, 500), /permissionMode: isRemoteRefusedMode\(permissionMode\.value\) \? '' : permissionMode\.value/)
  assert.match(app, /reason === 'permission_mode_not_allowed'\s*\? t\('controller\.app\.permissionModeRefused'\)/)
  // Both turn callbacks go through the same mapping.
  assert.equal(app.match(/store\.state\.notice = hostRejectedNotice\(reason\)/g)?.length, 2)
})

test('a remote desktop window offers only the allowed modes and stops echoing a refused one', () => {
  const chips = read('src/components/sessions/useComposerChips.ts')
  assert.match(chips, /markDefault\(isRemoteMode\(\) \? remotePermissionModeOptions\(t\) : permissionModeOptions\(t\),/)
  const core = read('src/components/sessions/useRunSessionCore.ts')
  assert.match(core, /permissionMode: \(isRemoteMode\(\) && isRemoteRefusedMode\(permissionMode\.value\) \? '' : permissionMode\.value\) \|\| null/)
  // The host can answer a refusal: it is logged, not an unhandled rejection.
  assert.match(core, /invoke\('set_run_meta', \{[\s\S]*?\}\)\.catch\(\(e\) => console\.warn\('\[runMeta\] set_run_meta failed', e\)\)/)
})

test('the refusal reads the same in every UI language', () => {
  for (const lang of ['en', 'vi']) {
    const controller = JSON.parse(read(`src/i18n/locales/${lang}/controller.json`))
    assert.ok(controller.app.permissionModeRefused?.trim(), `${lang} permissionModeRefused`)
    assert.ok(controller.composer.permDesktopOnly?.trim(), `${lang} permDesktopOnly`)
    const errors = JSON.parse(read(`src/i18n/locales/${lang}/errors.json`))
    assert.ok(errors.permissionModeNotAllowed?.trim(), `${lang} permissionModeNotAllowed`)
  }
})

test('a remote desktop\'s default-mode pickers offer only the allowed modes', () => {
  const pick = /isRemoteMode\(\) \? remotePermissionModeOptions\(t\) : permissionModeOptions\(t\)/
  assert.match(read('src/components/settings/SessionDefaultsSettings.vue'), pick)
  const project = read('src/components/ProjectSessionDefaults.vue')
  const select = project.slice(project.indexOf('const permissionSelect = computed('))
  assert.match(select.slice(0, 300), pick)
})

test('a refused default reads in the UI language and does not wedge the settings auto-save', () => {
  const form = read('src/components/settings/useSettingsForm.ts')
  const persist = form.match(/async function persistChanges\(\) \{([\s\S]*?)\n  \}/)[1]
  // Each key is saved (and remembered as saved) on its own, so one refusal holds back no other key.
  assert.match(persist, /for \(const \[key, value\] of changed\) \{\s*try \{\s*await invoke\('update_setting', \{ key, value: String\(value\) \}\)\s*Object\.assign\(lastSaved, \{ \[key\]: value \}\)/)
  // A refused mode snaps back to the stored one instead of being re-sent on every save.
  assert.match(persist, /if \(String\(e\)\.startsWith\('permission_mode_not_allowed:'\)\) \{\s*Object\.assign\(settings\.value, \{ \[key\]: lastSaved\[key as keyof AppSettings\] \}\)/)
  assert.match(persist, /toast\.error\(featureErrorMessage\(failures\[0\], t\) \?\? backendErrorText\(failures\[0\], t\)\)/)
  const project = read('src/components/ProjectSessionDefaults.vue')
  const save = project.slice(project.indexOf('async function save('))
  assert.match(save.slice(0, 700), /toast\.error\(backendErrorText\(e, t\)\)/)
})

test('the other bridge-reachable starts show the refusal in the UI language', () => {
  assert.match(read('src/components/InterruptedRunsBanner.vue'), /errors\[row\.run_id\] \? backendErrorText\(errors\[row\.run_id\], t\)/)
  const focus = read('src/components/focus/useFocusAiActions.ts')
  const errorText = focus.slice(focus.indexOf('function errorText('))
  assert.match(errorText.slice(0, 500), /const coded = backendErrorMessage\(e, t\)\s*if \(coded\) return coded/)
})
