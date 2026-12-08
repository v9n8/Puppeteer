// AU-37: the Codex plan review in the app — the mode a live session reports
// goes into the run's pick, and the plan prompt names the run's engine.
// Run: node --test src/lib/__tests__/codexPlanReview.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { applyModeApplied } from '../appliedPermissionMode.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')

test('an applied mode sets that run\'s pick, on screen or not, and leaves the others', () => {
  const picks = { a: 'plan', b: 'acceptEdits' }
  assert.deepEqual(applyModeApplied(picks, { run_id: 'a', mode: 'default' }), { a: 'default', b: 'acceptEdits' })
  assert.deepEqual(applyModeApplied(picks, { run_id: 'c', mode: 'default' }), { a: 'plan', b: 'acceptEdits', c: 'default' })
  assert.equal(applyModeApplied(picks, { run_id: 'b', mode: 'acceptEdits' }), picks, 'no change, same map')
  assert.equal(applyModeApplied(picks, { run_id: '', mode: 'default' }), picks)
  assert.equal(applyModeApplied(picks, { run_id: 'a', mode: '' }), picks)
})

test('every window listens for the applied mode and stops on unmount', () => {
  const src = read('../../components/sessions/useRunSessionCore.ts')
  assert.match(src, /listen<ModeApplied>\('run:mode_applied', \(e\) => \{\n\s+modePicks\.value = applyModeApplied\(modePicks\.value, e\.payload\)/)
  assert.match(src, /unmounted = true\n\s+modeUnlisten\?\.\(\)/)
})

test('the plan prompt names the run\'s engine, in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const p = JSON.parse(read(`../../i18n/locales/${lang}/permission.json`))
    for (const key of ['headerPlanFinished', 'noPlanDetails']) {
      assert.ok(p[key].includes('{engine}') && !p[key].includes('Claude'), `${lang}.${key}: ${p[key]}`)
      const without = p[`${key}NoEngine`]
      assert.ok(typeof without === 'string' && without && !without.includes('{engine}'), `${lang}.${key}NoEngine`)
    }
  }
  const vue = read('../../components/PermissionPrompt.vue')
  assert.match(vue, /if \(isPlan\.value\) return engineLabel\(props\.request\.engine, \(engine\) => t\('permission\.headerPlanFinished', \{ engine \}\), t\('permission\.headerPlanFinishedNoEngine'\)\)/)
  assert.match(vue, /engineLabel\(props\.request\.engine, \(engine\) => t\('permission\.noPlanDetails', \{ engine \}\), t\('permission\.noPlanDetailsNoEngine'\)\)/)
  assert.ok(vue.includes('{{ planText || noPlanDetails }}'))
})
