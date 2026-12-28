// The impact confirm flow (useImpactConfirm): preview, empty plan, apply with the
// shown fingerprint, one re-preview on `impact_changed`, errors to a toast.
// Loads the real composable with its imports rewritten to absolute paths and a
// toast stub (it records the toast's line and detail, the key as the line).
// Run: node --test src/lib/__tests__/useImpactConfirm.test.mjs
import { test, after, beforeEach } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'impact-confirm-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const write = (name, src) => { const p = path.join(tmp, name); fs.writeFileSync(p, src); return pathToFileURL(p).href }

const toastStub = write('toast.mjs', 'export const useToast = () => ({ toast: { error: (m, _d, _a, detail) => globalThis.__toasts.push(`${m} | ${detail}`) } })')
const i18nStub = write('i18n.mjs', 'export const i18n = { global: { t: (key) => key } }')
const file = write('useImpactConfirm.ts', fs.readFileSync(path.join(root, 'src/composables/useImpactConfirm.ts'), 'utf8')
  .replace("from 'vue'", `from '${u('node_modules/vue/index.mjs')}'`)
  .replace("from '@/lib/impactPlan'", `from '${u('src/lib/impactPlan.ts')}'`)
  .replace("from '@/composables/useToast'", `from '${toastStub}'`)
  .replace("from '@/i18n'", `from '${i18nStub}'`)
  .replace("from '@/lib/backendError'", `from '${u('src/lib/backendError.ts')}'`))
const { useImpactConfirm } = await import(file)
const { state, confirmImpact, showAppliedImpact, agree, cancel } = useImpactConfirm()

const flush = () => new Promise((r) => setImmediate(r))
const item = (id, type = 'clear') => ({
  kind: 'run', id, label: id, project_id: null,
  action: type === 'refuse' ? { type, reason_key: 'k' } : { type }, detail_key: null, params: {},
})
const plan = (items, fingerprint = 'fp1') => ({
  op: 'demo', target_label: 'Work', items, blocked: items.some((i) => i.action.type === 'refuse'), fingerprint, restore_note: false,
})

/** Preview returns the next plan of `plans` (the last one repeats); counts calls. */
function flow(plans, apply) {
  const calls = { preview: 0, apply: [] }
  const pending = confirmImpact({
    preview: async () => plans[Math.min(calls.preview++, plans.length - 1)],
    apply: async (fp) => { calls.apply.push(fp); return apply(fp, calls.apply.length) },
    opLabel: 'Delete account',
    danger: true,
  })
  return { calls, pending }
}

beforeEach(() => { globalThis.__toasts = [] })

test('an empty plan resolves empty with its fingerprint, without opening the dialog or applying', async () => {
  let opened = false
  const { calls, pending } = flow([plan([])], () => 'x')
  opened = state.open
  // The plain write sends it, so a plan that grew since the preview is refused.
  assert.deepEqual(await pending, { status: 'empty', fingerprint: 'fp1' })
  assert.equal(opened || state.open, false)
  assert.equal(calls.apply.length, 0)
})

test('Cancel resolves cancelled and never applies', async () => {
  const { calls, pending } = flow([plan([item('a')])], () => 'x')
  await flush()
  assert.equal(state.open, true)
  assert.equal(state.mode, 'confirm')
  assert.equal(state.danger, true)
  assert.equal(state.opLabel, 'Delete account')
  cancel()
  assert.deepEqual(await pending, { status: 'cancelled' })
  assert.equal(state.open, false)
  assert.equal(calls.apply.length, 0)
})

test('Agree applies with the shown fingerprint and resolves the result', async () => {
  const { calls, pending } = flow([plan([item('a')])], (fp) => `done ${fp}`)
  await flush()
  await agree()
  assert.deepEqual(await pending, { status: 'applied', result: 'done fp1' })
  assert.deepEqual(calls.apply, ['fp1'])
  assert.equal(state.open, false)
})

test('impact_changed previews once more, shows the new plan and applies its fingerprint', async () => {
  const { calls, pending } = flow([plan([item('a')], 'fp1'), plan([item('a'), item('b')], 'fp2')], (fp, n) => {
    if (n === 1) throw 'impact_changed: the affected items changed since the preview'
    return fp
  })
  await flush()
  await agree()
  assert.equal(calls.preview, 2)
  assert.equal(state.open, true)
  assert.equal(state.changed, true)
  assert.equal(state.busy, false)
  assert.equal(state.plan.items.length, 2)
  await agree()
  assert.deepEqual(await pending, { status: 'applied', result: 'fp2' })
  assert.deepEqual(calls.apply, ['fp1', 'fp2'])
  assert.equal(globalThis.__toasts.length, 0)
})

test('a second impact_changed fails with one error toast and closes', async () => {
  const { calls, pending } = flow([plan([item('a')], 'fp1'), plan([item('a')], 'fp2')], () => {
    throw new Error('impact_changed: again')
  })
  await flush()
  await agree()
  await agree()
  assert.deepEqual(await pending, { status: 'failed', error: 'impact_changed: again' })
  assert.equal(calls.preview, 2)
  assert.deepEqual(globalThis.__toasts, ['errors.impact.failed | impact_changed: again'])
  assert.equal(state.open, false)
})

test('another apply error fails with a translated toast, its message as detail, and closes', async () => {
  const { calls, pending } = flow([plan([item('a')])], () => { throw 'db_locked: busy' })
  await flush()
  await agree()
  assert.deepEqual(await pending, { status: 'failed', error: 'db_locked: busy' })
  assert.equal(calls.preview, 1)
  assert.deepEqual(globalThis.__toasts, ['errors.impact.failed | db_locked: busy'])
  assert.equal(state.open, false)
})

test('a failed preview toasts and never opens the dialog', async () => {
  const pending = confirmImpact({ preview: async () => { throw 'project_missing: gone' }, apply: async () => 'x', opLabel: 'Op' })
  assert.deepEqual(await pending, { status: 'failed', error: 'project_missing: gone' })
  assert.equal(state.open, false)
  assert.deepEqual(globalThis.__toasts, ['errors.impact.failed | project_missing: gone'])
})

test('a second confirm while one is active resolves cancelled at once and leaves the first alone', async () => {
  const first = flow([plan([item('a')])], () => 'first')
  await flush()
  const second = await confirmImpact({ preview: async () => plan([item('z')]), apply: async () => 'second', opLabel: 'Other' })
  assert.deepEqual(second, { status: 'cancelled' })
  assert.equal(state.opLabel, 'Delete account')
  await agree()
  assert.deepEqual(await first.pending, { status: 'applied', result: 'first' })
})

test('a blocked plan cannot be applied; Close resolves cancelled', async () => {
  const { calls, pending } = flow([plan([item('a'), item('live', 'refuse')])], () => 'x')
  await flush()
  assert.equal(state.plan.blocked, true)
  await agree()
  assert.equal(calls.apply.length, 0)
  assert.equal(state.open, true)
  cancel()
  assert.deepEqual(await pending, { status: 'cancelled' })
})

test('showAppliedImpact opens a read-only view that only closes', async () => {
  showAppliedImpact({ op: 'delete_account', target_label: 'Work', count: 1, items: [item('a')] }, 'Delete account')
  assert.equal(state.open, true)
  assert.equal(state.mode, 'view')
  assert.equal(state.plan.items.length, 1)
  assert.equal(state.changed, false)
  await agree()
  assert.equal(state.open, true)
  cancel()
  assert.equal(state.open, false)
})

test('showAppliedImpact never replaces a pending confirm', async () => {
  const { pending } = flow([plan([item('a')])], () => 'x')
  await flush()
  showAppliedImpact({ op: 'other', target_label: 'Other', count: 1, items: [item('b')] }, 'Other')
  assert.equal(state.mode, 'confirm')
  assert.equal(state.plan.items[0].id, 'a')
  cancel()
  assert.deepEqual(await pending, { status: 'cancelled' })
})
