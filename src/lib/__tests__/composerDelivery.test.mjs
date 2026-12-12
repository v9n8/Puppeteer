// A message on its way out, after the budget and the echo: a steer goes into
// the turn in flight; one the backend finds no turn for (no_turn / ended) goes
// out as the normal follow-up it would have been, quotes, images, file paths
// and budget override included, never asked again. One the engine refused
// comes back as 'returned' with its echo gone, never replayed as a turn.
// Loads the real useComposerDelivery with its `@/` import rewritten; the run
// store, live store and resume are stubs that record what was called.
// Run: node --test src/lib/__tests__/composerDelivery.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'composer-delivery-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const file = path.join(tmp, 'useComposerDelivery.ts')
fs.writeFileSync(file, fs.readFileSync(path.join(root, 'src/components/sessions/useComposerDelivery.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from '@/lib/quote'", `from '${u('src/lib/quote.ts')}'`))
const { useComposerDelivery } = await import(pathToFileURL(file).href)

const png = { media_type: 'image/png', data: 'iVBORw0KGgo=' }
const quote = { id: 'q1', kind: 'text', excerpt: 'quoted line' }
const prompt = '> quoted line\n\nfix the test\n\n@/repo/a.ts'

/** A run `run-1` whose live status is `status`; `steer` is what the backend answers a steer. */
function setup({ status = 'running', steer = 'steered', sendFails = false, resumeFails = null } = {}) {
  const calls = []
  const doneCallbacks = new Set()
  const earlier = { kind: 'assistant', text: 'working on it' }
  const sent = { kind: 'user', text: prompt, images: [png], echoPending: true }
  const session = { status, entries: [earlier, sent] }
  const currentRunId = { value: 'run-1' }
  const deps = {
    live: {
      get: (id) => (id === 'run-1' ? session : undefined),
      onDone: (id, cb) => { doneCallbacks.add(cb); return () => doneCallbacks.delete(cb) },
      noteTurnSent: (id) => calls.push(['noteTurnSent', id]),
      replaceEntries: (id, entries) => { session.entries = entries },
    },
    currentRunId,
    runsStore: {
      steerRun: async (...a) => { calls.push(['steer_run', ...a]); return steer },
      sendUserMessage: async (...a) => {
        calls.push(['send_user_message', ...a])
        if (sendFails) throw new Error('run not active')
        return 7
      },
    },
    noteSentQuotes: (id, set) => calls.push(['noteSentQuotes', id, set]),
    loadQuotes: (id) => calls.push(['loadQuotes', id]),
    resume: async (...a) => {
      calls.push(['resume', ...a])
      if (resumeFails) throw new Error(resumeFails)
    },
  }
  const { deliver } = useComposerDelivery(deps)
  const go = (over = {}) => deliver('run-1', {
    prompt, images: [png], quotes: [quote], override: true, steer: true, running: true, sent, runEngine: 'codex', ...over,
  })
  const done = (s = 'completed') => { session.status = s; for (const cb of [...doneCallbacks]) cb(s) }
  return { go, calls, sent, done, doneCallbacks, session, earlier, currentRunId }
}

const names = (calls) => calls.map((c) => c[0])

test('a steer the engine took: one steer_run, no follow-up, the echo kept as it is', async () => {
  const { go, calls, sent } = setup()
  assert.equal(await go({ steerId: 'steer-1' }), 'sent')
  // Named, so a late delivery finds its held copy.
  assert.deepEqual(calls, [['steer_run', 'run-1', prompt, [png], true, 'steer-1']])
  assert.equal(sent.quoteSet, undefined)
  assert.equal(sent.turn, undefined)
})

test('no turn left in a live session: one normal follow-up, no resume, Rewind turn and quote cards set', async () => {
  const { go, calls, sent } = setup({ steer: 'no_turn' })
  assert.equal(await go(), 'sent')
  assert.deepEqual(names(calls), ['steer_run', 'noteSentQuotes', 'send_user_message', 'noteTurnSent', 'loadQuotes'])
  const send = calls.find((c) => c[0] === 'send_user_message')
  const [, id, content, images, override, quotes] = send
  assert.deepEqual([id, content, images, override], ['run-1', prompt, [png], true])
  assert.equal(quotes.set, sent.quoteSet)
  assert.deepEqual(quotes.items, [{ kind: 'text', excerpt: 'quoted line', note: '' }])
  assert.equal(sent.turn, 7)
  assert.match(sent.quoteSet, /^[0-9a-f-]{36}$/)
})

test('a steer the engine refused comes back: its echo goes, no follow-up, no resume', async () => {
  const { go, calls, session, earlier } = setup({ steer: 'refused' })
  assert.equal(await go(), 'returned')
  assert.deepEqual(names(calls), ['steer_run'])
  assert.deepEqual(session.entries, [earlier])
})

test('the session ended while another session is on screen: it comes back, no resume with these picks', async () => {
  const { go, calls, done, session, earlier, currentRunId } = setup({ steer: 'ended' })
  const pending = go()
  currentRunId.value = 'run-2'
  await new Promise((r) => setTimeout(r, 20))
  done()
  assert.equal(await pending, 'returned')
  assert.deepEqual(names(calls), ['steer_run'])
  assert.deepEqual(session.entries, [earlier])
})

test('the session ended: waits for its run:done, then resumes and sends the follow-up', async () => {
  const { go, calls, done, doneCallbacks } = setup({ steer: 'ended' })
  const pending = go()
  await new Promise((r) => setTimeout(r, 20))
  assert.deepEqual(names(calls), ['steer_run'], 'nothing resumes while the old session is still up')
  assert.equal(doneCallbacks.size, 1)
  done()
  assert.equal(await pending, 'sent')
  assert.equal(doneCallbacks.size, 0)
  assert.deepEqual(names(calls), ['steer_run', 'noteSentQuotes', 'resume', 'send_user_message', 'loadQuotes'])
  assert.deepEqual(calls.find((c) => c[0] === 'resume'), ['resume', 'run-1', prompt, 'codex', true])
})

test('the session ended and this window already heard it: resumes at once', async () => {
  const { go, calls } = setup({ status: 'completed', steer: 'ended' })
  assert.equal(await go(), 'sent')
  assert.deepEqual(names(calls), ['steer_run', 'noteSentQuotes', 'resume', 'send_user_message', 'loadQuotes'])
})

test('no longer running once the budget was confirmed: no steer_run, a resume and a follow-up', async () => {
  const { go, calls } = setup()
  assert.equal(await go({ running: false }), 'sent')
  assert.deepEqual(names(calls), ['noteSentQuotes', 'resume', 'send_user_message', 'loadQuotes'])
})

test('with Steer off a running session gets a follow-up, never a steer_run', async () => {
  const { go, calls } = setup()
  assert.equal(await go({ steer: false }), 'sent')
  assert.deepEqual(names(calls), ['noteSentQuotes', 'send_user_message', 'noteTurnSent', 'loadQuotes'])
})

test('a follow-up that fails after no_turn rejects, for the caller to report and keep the message', async () => {
  const { go } = setup({ steer: 'no_turn', sendFails: true })
  await assert.rejects(go(), /run not active/)
})

test('a refused resume sends nothing and drops the echo, so the message goes back', async () => {
  const { go, calls, session, earlier } = setup({ status: 'done', resumeFails: 'Model claude-opus-5-5 is not available for this account and project. Pick another model.' })
  await assert.rejects(go({ steer: false, running: false }), /not available for this account/)
  assert.deepEqual(names(calls), ['noteSentQuotes', 'resume'])
  assert.deepEqual(session.entries, [earlier])
})
