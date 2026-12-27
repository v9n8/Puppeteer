// Run: node --test src/lib/__tests__/accountDelete.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { deleteWithImpact } from '../accountDelete.ts'

const plan = (items) => ({ op: 'delete_claude_account', target_label: 'A', items, blocked: false, fingerprint: 'fp-1', restore_note: false })

/** `dialog` plays the impact dialog: it gets the options and its call number, and returns its result. */
function stubs({ dialog, plain = true, apply } = {}) {
  const calls = { apply: [], plain: 0, options: null, dialogs: 0 }
  const deps = {
    confirmImpact: async (options) => {
      calls.options = options
      calls.dialogs += 1
      return dialog(options, calls.dialogs)
    },
    preview: async () => plan([]),
    apply: async (fp) => {
      calls.apply.push(fp)
      if (apply) await apply(fp)
    },
    confirmPlain: async () => {
      calls.plain += 1
      return plain
    },
    opLabel: 'Delete account',
  }
  return { calls, deps }
}

test('an agreed plan deletes with its fingerprint, red button, no plain confirm', async () => {
  const { calls, deps } = stubs({ dialog: async (o) => ({ status: 'applied', result: await o.apply('fp-1') }) })
  assert.equal(await deleteWithImpact(deps), 'deleted')
  assert.deepEqual(calls.apply, ['fp-1'])
  assert.equal(calls.plain, 0)
  assert.equal(calls.options.danger, true)
  assert.equal(calls.options.opLabel, 'Delete account')
})

test('a cancelled plan deletes nothing', async () => {
  const { calls, deps } = stubs({ dialog: async () => ({ status: 'cancelled' }) })
  assert.equal(await deleteWithImpact(deps), 'cancelled')
  assert.deepEqual(calls.apply, [])
  assert.equal(calls.plain, 0)
})

test('a failure the dialog toasted is reported as failed, no second confirm', async () => {
  const { calls, deps } = stubs({ dialog: async () => ({ status: 'failed', error: 'x' }) })
  assert.equal(await deleteWithImpact(deps), 'failed')
  assert.equal(calls.plain, 0)
})

const empty = (fingerprint) => ({ status: 'empty', fingerprint })

test('an empty plan keeps the plain confirm and deletes with the empty plan\'s fingerprint', async () => {
  const yes = stubs({ dialog: async () => empty('fp-0') })
  assert.equal(await deleteWithImpact(yes.deps), 'deleted')
  assert.deepEqual(yes.calls.apply, ['fp-0'])
  assert.equal(yes.calls.plain, 1)

  const no = stubs({ dialog: async () => empty('fp-0'), plain: false })
  assert.equal(await deleteWithImpact(no.deps), 'cancelled')
  assert.deepEqual(no.calls.apply, [])
})

test('without a plain confirm an empty plan deletes without asking', async () => {
  const { calls, deps } = stubs({ dialog: async () => empty('fp-0') })
  delete deps.confirmPlain
  assert.equal(await deleteWithImpact(deps), 'deleted')
  assert.deepEqual(calls.apply, ['fp-0'])
  assert.equal(calls.plain, 0)
})

/** The plain write is refused once with impact_changed; the 2nd dialog returns `second`. */
function raced(second) {
  return stubs({
    dialog: async (o, n) => (n === 1 ? empty('fp-0') : second(o)),
    apply: async (fp) => { if (fp === 'fp-0') throw 'impact_changed: the plan changed' },
  })
}

test('impact_changed on the plain delete shows the dialog again with the new plan', async () => {
  const { calls, deps } = raced(async (o) => ({ status: 'applied', result: await o.apply('fp-1') }))
  assert.equal(await deleteWithImpact(deps), 'deleted')
  assert.equal(calls.dialogs, 2)
  assert.deepEqual(calls.apply, ['fp-0', 'fp-1'])
  assert.equal(calls.plain, 1)
  assert.equal(calls.options.danger, true)
})

test('the dialog shown again can be cancelled or fail: nothing more is applied', async () => {
  const cancelled = raced(async () => ({ status: 'cancelled' }))
  assert.equal(await deleteWithImpact(cancelled.deps), 'cancelled')
  assert.deepEqual(cancelled.calls.apply, ['fp-0'])

  const failed = raced(async () => ({ status: 'failed', error: 'x' }))
  assert.equal(await deleteWithImpact(failed.deps), 'failed')
  assert.deepEqual(failed.calls.apply, ['fp-0'])
})

test('a second empty plan deletes with its own fingerprint, without asking again', async () => {
  const { calls, deps } = raced(async () => empty('fp-2'))
  assert.equal(await deleteWithImpact(deps), 'deleted')
  assert.deepEqual(calls.apply, ['fp-0', 'fp-2'])
  assert.equal(calls.plain, 1)
})

test('only one re-run: a second impact_changed goes to the caller', async () => {
  const { calls, deps } = stubs({
    dialog: async (o, n) => empty(`fp-${n}`),
    apply: async () => { throw 'impact_changed: again' },
  })
  await assert.rejects(deleteWithImpact(deps), (e) => e === 'impact_changed: again')
  assert.equal(calls.dialogs, 2)
  assert.deepEqual(calls.apply, ['fp-1', 'fp-2'])
})

test('an error of the plain path goes to the caller', async () => {
  const { calls, deps } = stubs({ dialog: async () => empty('fp-0'), apply: async () => { throw 'codex_account_in_use: busy' } })
  await assert.rejects(deleteWithImpact(deps), (e) => e === 'codex_account_in_use: busy')
  assert.equal(calls.dialogs, 1)
})
