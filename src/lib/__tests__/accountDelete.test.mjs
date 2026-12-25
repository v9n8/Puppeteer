// Run: node --test src/lib/__tests__/accountDelete.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { deleteWithImpact } from '../accountDelete.ts'

const plan = (items) => ({ op: 'delete_claude_account', target_label: 'A', items, blocked: false, fingerprint: 'fp-1', restore_note: false })

/** `dialog` plays the impact dialog: it gets the options and returns its result. */
function stubs({ dialog, plain = true, apply } = {}) {
  const calls = { apply: [], plain: 0, options: null }
  const deps = {
    confirmImpact: async (options) => {
      calls.options = options
      return dialog(options)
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

test('an empty plan keeps the plain confirm and deletes without a fingerprint', async () => {
  const yes = stubs({ dialog: async () => ({ status: 'empty' }) })
  assert.equal(await deleteWithImpact(yes.deps), 'deleted')
  assert.deepEqual(yes.calls.apply, [null])
  assert.equal(yes.calls.plain, 1)

  const no = stubs({ dialog: async () => ({ status: 'empty' }), plain: false })
  assert.equal(await deleteWithImpact(no.deps), 'cancelled')
  assert.deepEqual(no.calls.apply, [])
})

test('an error of the plain path goes to the caller', async () => {
  const { deps } = stubs({ dialog: async () => ({ status: 'empty' }), apply: async () => { throw 'codex_account_in_use: busy' } })
  await assert.rejects(deleteWithImpact(deps), (e) => e === 'codex_account_in_use: busy')
})
