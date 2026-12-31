// Runtime test of the schedule editor's time rows: the real ScheduleWhenSection.vue and its
// real TimePickers, compiled by Vite and mounted by Vue's custom renderer on the in-memory
// tree of ./codexContextRuntime/. A host plays the drawer: it applies the section's patches
// and keeps its last `picker-invalid`, which is what keeps Save off. Only the Tauri bridge
// is a fixture (the preview's `preview_schedule` answers no slot).
//
// Run: node --test src/lib/__tests__/scheduleWhenRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals, dispatch, findAll, nodeOps } from './codexContextRuntime/dom.mjs'

installGlobals()
const { createRenderer, defineComponent, h, ref } = await import('vue')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')
const { installTauri } = await import('./codexContextRuntime/tauri.mjs')

const T = { timeout: 120_000 }
const { createApp } = createRenderer(nodeOps)

let vite, Section, emptyForm, i18n, setLocale
before(async () => {
  vite = await startVite()
  Section = (await vite.load('src/components/schedules/ScheduleWhenSection.vue')).default
  ;({ emptyForm } = await vite.load('src/lib/schedules.ts'))
  ;({ i18n, setLocale } = await vite.load('src/i18n/index.ts'))
  installTauri((cmd) => (cmd === 'preview_schedule' ? [] : null))
}, T)
after(async () => { await vite?.close() })

async function mount(times) {
  setLocale('en')
  const form = ref({ ...emptyForm('p1'), weekdays: [1], times })
  const invalid = ref(false)
  const errors = []
  const Host = defineComponent({
    setup: () => () =>
      h(Section, {
        form: form.value,
        shownError: null,
        onPatch: (p) => { form.value = { ...form.value, ...p } },
        onTouch: () => {},
        onPickerInvalid: (bad) => { invalid.value = bad },
      }),
  })
  const app = createApp(Host)
  app.config.errorHandler = (err, _vm, info) => errors.push({ err, info })
  app.config.warnHandler = () => {}
  app.use(i18n)
  const root = nodeOps.createElement('div')
  app.mount(root)
  await settle()
  const byLabel = (label) => findAll(root, (n) => n.attrs?.['aria-label'] === label)[0]
  return {
    form, invalid, errors, app, byLabel,
    /** Type text the picker cannot read into time row `n` (1-based) and leave it. */
    async typeBad(n) {
      const input = byLabel(`Time ${n}`)
      assert.ok(input, `time ${n} is shown`)
      input.value = '259'
      dispatch(input, 'input')
      dispatch(input, 'blur')
      await settle()
    },
    async remove(time) {
      const button = byLabel(`Remove ${time}`)
      assert.ok(button, `× of ${time} is shown`)
      dispatch(button, 'click')
      await settle()
    },
  }
}

test('removing the time row that holds unreadable text lets Save go on again', T, async () => {
  for (const [row, time] of [[1, '08:00'], [2, '09:00'], [3, '10:00']]) {
    const s = await mount(['08:00', '09:00', '10:00'])
    await s.typeBad(row)
    assert.equal(s.invalid.value, true, `row ${row}: Save waits`)
    await s.remove(time)
    assert.deepEqual(s.form.value.times, ['08:00', '09:00', '10:00'].filter((x) => x !== time))
    assert.equal(s.invalid.value, false, `row ${row} removed: Save is on again`)
    assert.deepEqual(s.errors, [])
    s.app.unmount()
  }
})

test('removing a good row keeps another row unreadable, and its own flag', T, async () => {
  const s = await mount(['08:00', '09:00', '10:00'])
  await s.typeBad(3)
  await s.remove('08:00')
  assert.deepEqual(s.form.value.times, ['09:00', '10:00'])
  assert.equal(s.invalid.value, true, 'the 10:00 row still holds its bad text')
  // Two bad rows: removing one keeps Save off for the other.
  await s.typeBad(1)
  await s.remove('10:00')
  assert.deepEqual(s.form.value.times, ['09:00'])
  assert.equal(s.invalid.value, true, '09:00 is still unreadable')
  assert.equal(s.byLabel('Remove 09:00'), undefined, 'the last row has no ×')
  assert.deepEqual(s.errors, [])
  s.app.unmount()
})
