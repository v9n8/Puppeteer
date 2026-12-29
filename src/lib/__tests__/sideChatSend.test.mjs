// Unit tests for lib/sideChatSend.ts (SE-55 rework): a message sent into a side
// chat waiting on background tasks, racing the backend closing that process.
// Run: node --test src/lib/__tests__/sideChatSend.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const { sideSend, sideSendFoundEnded, sideWithoutEcho } = await import('../sideChatSend.ts')

/** Fake steps recording each call; `sends` answers the sends in order (an Error throws). */
function steps({ status = 'running', sends = [1], resumeFails = false } = {}) {
  const calls = []
  let now = status
  let done = null
  const d = {
    calls,
    end(next) {
      now = next
      done?.(next)
    },
    status: () => now,
    setStatus(s) {
      calls.push(`status:${s}`)
      now = s
    },
    onDone(cb) {
      calls.push('onDone')
      done = cb
      return () => {
        calls.push('offDone')
        done = null
      }
    },
    async resume() {
      calls.push('resume')
      if (resumeFails) throw new Error('session_model_unavailable: gone')
    },
    async send() {
      calls.push('send')
      const answer = sends.shift()
      if (answer instanceof Error) throw answer
      return answer
    },
    noteTurnSent: () => calls.push('noteTurnSent'),
    dropEcho: () => calls.push('dropEcho'),
  }
  return d
}

test('sideSendFoundEnded: the backend answers for a process that closed or is closing its input', () => {
  for (const e of ['run not active', 'run does not accept follow-up input', 'run is not accepting input', 'write stdin: Broken pipe']) {
    assert.equal(sideSendFoundEnded(e), true, e)
    assert.equal(sideSendFoundEnded(new Error(e)), true, `Error(${e})`)
  }
  for (const e of ['run is stopping', 'session_model_unavailable: gone', '', null, undefined, { message: 'run not active' }]) {
    assert.equal(sideSendFoundEnded(e), false, String(e))
  }
})

test('sideSend: into a live process waiting on background tasks, the turn is noted after the send', async () => {
  const d = steps()
  await sideSend('running', d)
  assert.deepEqual(d.calls, ['send', 'noteTurnSent'])
})

test('sideSend: an ended run is resumed first, and no turn is noted (the resume started it)', async () => {
  const d = steps({ status: 'done' })
  await sideSend('done', d)
  assert.deepEqual(d.calls, ['status:running', 'resume', 'send'])
})

test('sideSend: the process closed as Send was pressed: wait for its end, then resume and send once', async () => {
  const d = steps({ sends: [new Error('run does not accept follow-up input'), 7] })
  const going = sideSend('running', d)
  await new Promise((r) => setTimeout(r, 0))
  // Still waiting: a resume is refused while the old session is registered.
  assert.deepEqual(d.calls, ['send', 'onDone'])
  d.end('completed')
  await going
  assert.deepEqual(d.calls, ['send', 'onDone', 'offDone', 'status:running', 'resume', 'send'])
})

test('sideSend: the run end already heard: resume and send at once', async () => {
  const d = steps({ sends: [new Error('run not active'), 7] })
  d.end('completed')
  await sideSend('running', d)
  assert.deepEqual(d.calls, ['send', 'status:running', 'resume', 'send'])
})

test('sideSend: a refusal on a live process never puts back a stale `running`; the echo goes', async () => {
  // run:done reached the store before the refusal: the status is no longer running.
  const d = steps({ sends: [new Error('run is stopping')] })
  d.end('cancelled')
  await assert.rejects(sideSend('running', d), /run is stopping/)
  assert.deepEqual(d.calls, ['send', 'dropEcho'])
  assert.equal(d.status(), 'cancelled')
})

test('sideSend: the resume after a closed process fails: the status it saw comes back, not `running`', async () => {
  const d = steps({ sends: [new Error('run not active')], resumeFails: true })
  d.end('completed')
  await assert.rejects(sideSend('running', d), /session_model_unavailable/)
  assert.deepEqual(d.calls, ['send', 'status:running', 'resume', 'status:completed', 'dropEcho'])
  assert.equal(d.status(), 'completed')
})

test('sideSend: a failed resume of an ended run puts its status back and drops the echo', async () => {
  const d = steps({ status: 'done', resumeFails: true })
  await assert.rejects(sideSend('done', d), /session_model_unavailable/)
  assert.deepEqual(d.calls, ['status:running', 'resume', 'status:done', 'dropEcho'])
})

test('sideSend: the retried send fails too: one retry only, then the error', async () => {
  const d = steps({ sends: [new Error('run not active'), new Error('run not active')] })
  d.end('completed')
  await assert.rejects(sideSend('running', d), /run not active/)
  assert.deepEqual(d.calls, ['send', 'status:running', 'resume', 'send', 'status:completed', 'dropEcho'])
})

test('sideWithoutEcho: the echo goes; the history mark steps back only when the echo sat under it', () => {
  const [a, b, sent, c] = [{ k: 'a' }, { k: 'b' }, { k: 'sent' }, { k: 'c' }]
  // Streamed after the last log read: the mark stays.
  assert.deepEqual(sideWithoutEcho([a, b, sent, c], sent, 2), { entries: [a, b, c], mark: 2 })
  // A log read taken after the echo (a tab switch meanwhile): the mark follows it back.
  assert.deepEqual(sideWithoutEcho([a, b, sent, c], sent, 4), { entries: [a, b, c], mark: 3 })
  assert.equal(sideWithoutEcho([a, b], sent, 2), null)
})
