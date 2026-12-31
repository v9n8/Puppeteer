// Turning a model off (Settings › Model), narrowing a project's list (Project › Model)
// and changing the global default model all show the impact dialog before saving,
// instead of a toast after it. Source checks plus the impactModel strings.
// Run: node --test src/lib/__tests__/modelImpactWiring.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'

const url = (p) => new URL(p, import.meta.url)
const read = (p) => readFileSync(url(p), 'utf8')

const SETTING_PLACES = ['claude_model', 'codex_model', 'translate_model', 'translate_codex_model', 'claude_fallback_model']
// Every impactModel key the backend (model_policy/save_impact.rs, project_save.rs) and
// the UI emit, with the placeholders its sentence must keep.
const KEYS = {
  'op.saveList': [],
  'op.saveProjectList': [],
  'op.globalDefault': [],
  ...Object.fromEntries([...SETTING_PLACES, 'project_claude', 'project_codex'].map((p) => [`move.${p}`, ['{from}', '{to}']])),
  ...Object.fromEntries(
    [...SETTING_PLACES, 'codex_fallback_model', 'claude_subagent_model', 'project_claude', 'project_codex'].map((p) => [`clear.${p}`, ['{from}']]),
  ),
  'clear.schedule': ['{from}'],
  routing: ['{n}'],
  routingReason: [],
  sessions: ['{n}', '{models}'],
  sessionsReason: [],
  followedOff: ['{model}'],
  followedOffReason: [],
  followerBlocked: ['{model}'],
  followerBlockedReason: [],
}

const lookup = (obj, dotted) => dotted.split('.').reduce((o, k) => o?.[k], obj)

test('every impactModel key exists in en and vi with its placeholders', () => {
  for (const lang of ['en', 'vi']) {
    const messages = JSON.parse(read(`../../i18n/locales/${lang}/impactModel.json`))
    for (const [key, placeholders] of Object.entries(KEYS)) {
      const text = lookup(messages, key)
      assert.equal(typeof text, 'string', `${lang} ${key}`)
      assert.ok(text.trim(), `${lang} ${key}`)
      for (const p of placeholders) assert.ok(text.includes(p), `${lang} ${key} keeps ${p}`)
    }
  }
})

test('the literal impactModel keys in the Rust plans are listed', () => {
  const rust = ['save_impact.rs', 'project_save.rs'].map((f) => read(`../../../src-tauri/src/model_policy/${f}`)).join('\n')
  const literals = [...rust.matchAll(/"impactModel\.([A-Za-z.]+)"/g)].map((m) => m[1])
  assert.ok(literals.length >= 6, literals.join(', '))
  for (const key of literals) assert.ok(key in KEYS, key)
  // The formatted ones: `impactModel.{move,clear}.<place>` and `.project_<engine>`.
  assert.match(rust, /format!\("impactModel\.\{verb\}\.project_\{engine\}"\)/)
  assert.match(rust, /format!\("impactModel\.\{verb\}\.\{\}", change\.place\)/)
})

test('Settings › Model saves through the impact plan, the summary dialog only when nothing moves', () => {
  const src = read('../../components/settings/ModelSettings.vue')
  assert.match(src, /confirmImpact\(\{/)
  assert.match(src, /invoke<ImpactPlan>\('preview_save_enabled_models', \{ value \}\)/)
  assert.match(src, /invoke\('save_enabled_models', \{ value, expectedFingerprint: fingerprint \}\)/)
  assert.match(src, /expectedFingerprint: pending\.value\.fingerprint/)
  assert.match(src, /r\.status === 'empty'/)
  assert.doesNotMatch(src, /dryRun/)
  assert.doesNotMatch(read('../../components/settings/ModelSaveDialog.vue'), /DefaultChange|RoutingChange|openSection|openProject/)
})

test('Project › Model asks in the impact dialog, not the old confirm', () => {
  const src = read('../../components/projects/ProjectModels.vue')
  assert.match(src, /confirmImpact\(/)
  assert.doesNotMatch(src, /useConfirm\b/)
  assert.match(read('../../stores/projects.ts'), /invoke<ImpactPlan>\('preview_save_project_enabled_models'/)
})

function sourceFiles(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = `${dir}/${name}`
    if (statSync(path).isDirectory()) return name === '__tests__' ? [] : sourceFiles(path)
    return /\.(ts|vue|json)$/.test(name) ? [path] : []
  })
}

test('a new global default model asks before the save; the old toast is gone', () => {
  assert.equal(existsSync(url('../../components/settings/warnBlockedFollowers.ts')), false)
  const form = read('../../components/settings/useSettingsForm.ts')
  assert.doesNotMatch(form, /warnBlockedFollowers/)
  const asked = form.indexOf('await confirmBlockedFollowers(')
  assert.ok(asked > 0 && asked < form.indexOf("await invoke('update_setting'"))
  // A debounced save during the open dialog waits for it rather than asking again.
  assert.match(form, /if \(confirming\) \{\s*scheduleSave\(\)\s*return\s*\}/)
  // Cancel puts the followed keys back to the saved values.
  assert.match(form, /if \(!ok\) \{[\s\S]*?lastSaved\[key\]/)
  const confirm = read('../../components/settings/confirmBlockedFollowers.ts')
  assert.match(confirm, /followerNoticePlan\(/)
  assert.match(confirm, /r\.status === 'applied' \|\| r\.status === 'empty'/)
  const src = url('../..').pathname.replace(/\/$/, '')
  for (const file of sourceFiles(src)) {
    assert.doesNotMatch(readFileSync(file, 'utf8'), /followersBlocked/, file)
  }
})

test('the Settings window hosts the impact dialog too', () => {
  // Settings may run in its own OS window, which does not mount App.vue's host.
  assert.match(read('../../views/SettingsWindow.vue'), /<ImpactConfirmDialog \/>/)
})

test('the new commands are registered on the desktop only', () => {
  const handlers = read('../../../src-tauri/src/handlers.rs')
  const remote = read('../../../src-tauri/src/remote/command.rs')
  for (const cmd of ['preview_save_enabled_models', 'preview_save_project_enabled_models', 'save_project_enabled_models']) {
    assert.match(handlers, new RegExp(`::${cmd},`), cmd)
    assert.doesNotMatch(remote, new RegExp(`"${cmd}"`), cmd)
  }
})
