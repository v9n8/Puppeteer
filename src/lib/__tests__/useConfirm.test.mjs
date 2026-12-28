// Run: node --test src/composables/__tests__/useConfirm.test.mjs
// DoD i18n: the composable carries no English default; the host translates blanks.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { useConfirm } from '../../composables/useConfirm.ts'

test('DoD i18n: a confirm without labels leaves them blank for the host to translate', () => {
  const { state, confirm, respond } = useConfirm()
  const pending = confirm('Ẩn flag này?')
  assert.equal(state.cancelLabel, '')
  assert.equal(state.confirmLabel, '')
  assert.equal(state.title, '')
  respond(null)
  return pending
})

test('explicit labels are kept', () => {
  const { state, confirm, respond } = useConfirm()
  const pending = confirm({ message: 'x', cancelLabel: 'Hủy', confirmLabel: 'Xóa' })
  assert.equal(state.cancelLabel, 'Hủy')
  assert.equal(state.confirmLabel, 'Xóa')
  respond(null)
  return pending
})

test('focusCancel is kept when asked for and off again on the next plain confirm', async () => {
  const { state, confirm, respond } = useConfirm()
  const first = confirm({ message: 'x', focusCancel: true })
  assert.equal(state.focusCancel, true)
  respond(null)
  await first
  const second = confirm('y')
  assert.equal(state.focusCancel, false)
  respond(null)
  return second
})

test('focusConfirm is kept when asked for and off again on the next plain confirm', async () => {
  const { state, confirm, respond } = useConfirm()
  const first = confirm({ message: 'x', focusConfirm: true })
  assert.equal(state.focusConfirm, true)
  respond(null)
  await first
  const second = confirm('y')
  assert.equal(state.focusConfirm, false)
  respond(null)
  return second
})

test('details are kept when given and empty again on the next plain confirm', async () => {
  const { state, choose, confirm, respond } = useConfirm()
  const details = [{ title: 'f', sections: [{ label: 'env', items: [{ text: 'A' }] }] }]
  const first = choose({ message: 'x', altLabel: 'alt', details })
  assert.deepEqual(state.details, details)
  respond(null)
  await first
  const second = confirm('y')
  assert.deepEqual(state.details, [])
  respond(null)
  return second
})
