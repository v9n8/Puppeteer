// UX-211: a new session on the remote controller picks its effort in the Run
// settings popover. Levels follow the desktop chip (Claude: the model table;
// Codex: the session source's catalog, all four when it does not say); the pick
// rides once on the draft's first start_run, only when the shown model takes it.
// A started run never sends effort from the controller.
// Run: node --test src/lib/__tests__/controllerDraftEffort.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { draftEffortChoices, draftEffortLevels, draftEffortToSend } from '../../controller/draftEffort.ts'
import { claudeEffortLevels } from '../engineOptions.ts'
import { effortForLaunch } from '../composerChips.ts'
import { newSessionCmd } from '../../controller/protocol.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const t = (k) => `t:${k}`
const catalog = (sources = []) => ({ sources, projectDefaults: {}, defaultEngine: 'claude', accounts: { claude: [], codex: [] }, enabled: null })
const codexSource = (models) => ({ engine: 'codex', account_id: 'x1', models, default_model: null, reported_default: null })
const claude = (model) => ({ engine: 'claude', model, accountId: null })
const codex = (model, accountId = 'x1') => ({ engine: 'codex', model, accountId })
const FOUR = ['low', 'medium', 'high', 'xhigh']

test('a Claude model that takes effort: Default, then its levels in order', () => {
  const levels = draftEffortLevels(null, claude('claude-opus-4-7'), catalog())
  assert.deepEqual(levels, claudeEffortLevels('claude-opus-4-7'))
  assert.ok(levels.length)
  const choices = draftEffortChoices(t, '', levels)
  assert.deepEqual(choices.options.map((o) => o.value), ['', ...levels])
  assert.deepEqual(choices.options.map((o) => o.label), ['t:controller.composer.modelDefault', ...levels.map((l) => `t:settings.ai.effort.${l}`)])
  assert.equal(choices.shown, '')
})

test('a Claude model without effort has no select', () => {
  const levels = draftEffortLevels(null, claude('claude-haiku-4-5'), catalog())
  assert.deepEqual(levels, [])
  assert.equal(draftEffortChoices(t, 'high', levels), null)
})

test('Codex: the levels its source catalog lists, else the four (never max)', () => {
  const cat = catalog([codexSource([
    { value: 'gpt-x', label: 'gpt-x', effort_levels: ['medium', 'high'] },
    { value: 'gpt-y', label: 'gpt-y' },
  ])])
  assert.deepEqual(draftEffortLevels(null, codex('gpt-x'), cat), ['medium', 'high'])
  assert.deepEqual(draftEffortLevels(null, codex('gpt-y'), cat), FOUR)
  // No account: no source (the picker's own rule), so the catalog does not say.
  assert.deepEqual(draftEffortLevels(null, codex('gpt-x', null), cat), FOUR)
})

test('the first turn carries the pick only when the shown model takes it', () => {
  const levels = claudeEffortLevels('claude-opus-4-7')
  const high = newSessionCmd('p1', { text: 'go', effort: draftEffortToSend('high', levels) })
  assert.equal(high.action, 'start_run')
  assert.equal(high.project_id, 'p1')
  assert.equal(high.effort, 'high')
  const byDefault = newSessionCmd('p1', { text: 'go', effort: draftEffortToSend('', levels) })
  assert.equal('effort' in byDefault, false)
})

test('a pick the newly chosen model does not take is not sent and shows Default', () => {
  const noMax = claudeEffortLevels('claude-opus-4-5')
  assert.equal(noMax.includes('max'), false)
  assert.equal(draftEffortToSend('max', noMax), undefined)
  assert.equal('effort' in newSessionCmd('p1', { text: 'go', effort: draftEffortToSend('max', noMax) }), false)
  assert.equal(draftEffortChoices(t, 'max', noMax).shown, '')
  // The pick is kept: back on a model that takes it, it shows again.
  assert.equal(draftEffortChoices(t, 'max', claudeEffortLevels('claude-opus-4-7')).shown, 'max')
  // Claude → Codex: high stays, max falls back to Default.
  const codexLevels = draftEffortLevels(null, codex('gpt-y'), catalog([codexSource([{ value: 'gpt-y', label: 'gpt-y' }])]))
  assert.equal(draftEffortToSend('high', codexLevels), 'high')
  assert.equal(draftEffortToSend('max', codexLevels), undefined)
})

test('the send rule is the desktop launch rule (effortForLaunch)', () => {
  for (const levels of [claudeEffortLevels('claude-opus-4-7'), claudeEffortLevels('claude-opus-4-5'), [], FOUR]) {
    for (const pick of ['', 'low', 'xhigh', 'max', 'minimal']) assert.equal(draftEffortToSend(pick, levels), effortForLaunch(pick, levels), `${pick} ${levels}`)
  }
})

test('a started run, or nothing resolved yet, has no select', () => {
  assert.deepEqual(draftEffortLevels('run-1', claude('claude-opus-4-7'), catalog()), [])
  assert.deepEqual(draftEffortLevels(null, null, catalog()), [])
})

test('the select names its value for a screen reader', () => {
  const levels = claudeEffortLevels('claude-opus-4-7')
  assert.equal(draftEffortChoices(t, 'high', levels).ariaLabel, 't:settings.ai.defaultEffort: t:settings.ai.effort.high')
  assert.equal(draftEffortChoices(t, '', levels).ariaLabel, 't:settings.ai.defaultEffort: t:controller.composer.modelDefault')
})

const APP = read('../../controller/App.vue')
const appFn = (name) => {
  const m = APP.match(new RegExp(`^function ${name}\\([\\s\\S]*?^\\}`, 'm'))
  assert.ok(m, `App.vue: function ${name} not found`)
  return m[0]
}

test('App: only a new session sends effort, and a new draft starts at Default', () => {
  assert.match(appFn('sendNewSession'), /effort: draftEffortToSend\(effort\.value, effortLevels\.value\)/)
  assert.doesNotMatch(appFn('onSend'), /effort/)
  assert.match(appFn('startNewSession'), /effort\.value = ''/)
  assert.match(APP, /const effortLevels = computed\(\(\) => draftEffortLevels\(runId\.value, shownSelection\.value, pickerCatalog\.value\)\)/)
})

test('the pick passes App → SessionView → composer and back', () => {
  assert.match(APP, /:effort="effort"/)
  assert.match(APP, /:draft-effort-levels="effortLevels"/)
  assert.match(APP, /@update:effort="effort = \$event"/)
  const view = read('../../controller/components/SessionView.vue')
  assert.match(view, /:effort="effort"/)
  assert.match(view, /:draft-effort-levels="draftEffortLevels"/)
  assert.match(view, /@update:effort="emit\('update:effort', \$event\)"/)
})

test('the composer: the Effort select follows the model select, only when it has levels', () => {
  const composer = read('../../controller/components/SessionComposer.vue')
  const block = composer.match(/<div v-if="effortChoices"[\s\S]*?<\/div>/)
  assert.ok(block, 'no Effort block')
  const select = block[0].match(/<AppSelect[\s\S]*?\/>/)
  assert.ok(select, 'no Effort select')
  for (const attr of [
    ':model-value="effortChoices.shown"', 'data-controller-run-settings="effort"', ':options="effortChoices.options"',
    ':aria-label="effortChoices.ariaLabel"', `@update:model-value="emit('update:effort', $event)"`,
  ]) assert.ok(select[0].includes(attr), attr)
  const at = composer.indexOf(block[0])
  assert.ok(composer.indexOf('data-controller-run-settings="model"') < at, 'Effort must come after the model select')
  assert.ok(at < composer.indexOf('v-if="accountSelect.field"'), 'Effort must come before the account select')
  assert.match(composer, /const effortChoices = computed\(\(\) => draftEffortChoices\(t, props\.effort, props\.draftEffortLevels\)\)/)
})
