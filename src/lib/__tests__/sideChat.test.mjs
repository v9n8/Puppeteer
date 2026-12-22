// Unit tests for lib/sideChat.ts (side chat beside a session, TU-09).
// Run: node --test src/lib/__tests__/sideChat.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// sideChat.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const {
  SIDE_CHAT_DEFAULT_MODE, canSideChat, draftAfterSend, sideChatBlockReason, sideChatCanSend, sideChatEntries,
  sideChatErrorKey, sideChatOpenFailure, sideChatQuote, sideChatRestore, sideChatStep, withoutSideChats,
} = await import('../sideChat.ts')
const { PERMISSION_MODE_CHOICES } = await import('../engineOptions.ts')
const { composeWithQuotes, quoteInput } = await import('../quote.ts')

const run = (over = {}) => ({ id: 'm1', status: 'done', engine: 'claude', ...over })

test('offered for a Claude / Codex session, running or not; refused like Fork otherwise', () => {
  for (const r of [run(), run({ engine: 'codex' }), run({ status: 'running' }), run({ role: 'conductor' })]) {
    assert.equal(canSideChat(r), true, JSON.stringify(r))
    assert.equal(sideChatBlockReason(r), null)
  }
  assert.equal(sideChatBlockReason(run({ engine: 'shell' })), 'engine')
  assert.equal(sideChatBlockReason(run({ role: 'worker' })), 'fork_worker')
  assert.equal(sideChatBlockReason(run({ conductor_run_id: 'boss' })), 'fork_worker')
  assert.equal(sideChatBlockReason(run({ status: 'fetched' })), 'not_started')
  assert.equal(canSideChat(run({ status: 'fetched' })), false)
})

test('a new side chat starts in plan mode, one of the pickable modes', () => {
  assert.equal(SIDE_CHAT_DEFAULT_MODE, 'plan')
  assert.ok(PERMISSION_MODE_CHOICES.includes(SIDE_CHAT_DEFAULT_MODE))
})

test('refusals map to their own messages; anything else is shown as is', () => {
  assert.equal(sideChatErrorKey('source_busy'), 'run.sideChat.errors.source_busy')
  assert.equal(sideChatErrorKey('fork_worker'), 'run.sideChat.errors.fork_worker')
  assert.equal(sideChatErrorKey('disk full'), null)
})

test('step: Codex waits for the main turn, Claude opens at once, a second click opens nothing', () => {
  const side = (over = {}) => ({ status: 'done', session_id: null, ...over })
  // Codex refuses thread/fork while the main thread runs a turn.
  assert.equal(sideChatStep({ engine: 'codex', mainRunning: true, side: null, held: false }), 'wait')
  assert.equal(sideChatStep({ engine: 'codex', mainRunning: false, side: null, held: false }), 'open')
  assert.equal(sideChatStep({ engine: 'claude', mainRunning: true, side: null, held: false }), 'open')
  // Open already (or restored on reopening the main session): nothing to do.
  assert.equal(sideChatStep({ engine: 'codex', mainRunning: true, side: side(), held: false }), 'none')
  assert.equal(sideChatStep({ engine: 'claude', mainRunning: false, side: side(), held: false }), 'none')
  // A Codex side chat not started yet forks at its first send: held while the main runs.
  assert.equal(sideChatStep({ engine: 'codex', mainRunning: true, side: side(), held: true }), 'wait')
  assert.equal(sideChatStep({ engine: 'codex', mainRunning: false, side: side(), held: true }), 'send-held')
  assert.equal(sideChatStep({ engine: 'codex', mainRunning: true, side: side({ session_id: 'th2' }), held: true }), 'send-held')
  assert.equal(sideChatStep({ engine: 'claude', mainRunning: true, side: side(), held: true }), 'send-held')
})

test('bring back: an entry quote of the side chat that says where it came from; the prompt gets its text', () => {
  const anchor = { entryId: 'msg_1', block: 0, start: 0, end: 0 }
  const q = sideChatQuote('q1', 'Use a map here.', 'side-1', anchor)
  assert.deepEqual(q, {
    id: 'q1', kind: 'entry', excerpt: 'Use a map here.', run_id: 'side-1', source_entry_id: 'msg_1',
    block_index: 0, start: 0, end: 0, origin: 'side_chat',
  })
  // The saved quote points at the side chat's message; the origin stays on screen.
  const input = quoteInput(q)
  assert.equal(input.source_run_id, 'side-1')
  assert.equal('origin' in input, false)
  assert.equal(composeWithQuotes([q], 'Do it.'), '> Use a map here.\n\nDo it.')
  // No anchor (a selection outside a message): a plain quote, still marked.
  const plain = sideChatQuote('q2', 'Plain', 'side-1', null, 'why?')
  assert.deepEqual(plain, { id: 'q2', kind: 'text', excerpt: 'Plain', note: 'why?', origin: 'side_chat' })
  // A prompt anchor of the side chat is no answer: plain too.
  assert.equal(sideChatQuote('q3', 'x', 'side-1', { promptAt: 2, start: 0, end: 1 }).kind, 'text')
})

test('the panel renders both engines: Claude SDK messages and Codex items', () => {
  const claude = [
    JSON.stringify({ type: 'user', message: { role: 'user', content: 'What does f do?' } }),
    JSON.stringify({ type: 'assistant', message: { id: 'msg_1', role: 'assistant', content: [{ type: 'text', text: 'It maps.' }] }, parent_tool_use_id: null }),
    JSON.stringify({ type: 'result', subtype: 'success', is_error: false, result: 'It maps.' }),
  ]
  const codex = [
    JSON.stringify({ type: 'user', message: { role: 'user', content: 'Why?' } }),
    JSON.stringify({ type: 'assistant', message: { id: 'codex-1', role: 'assistant', content: [{ type: 'text', text: 'Speed.' }], phase: 'final_answer' } }),
    JSON.stringify({ type: 'result' }),
  ]
  const texts = (records) => sideChatEntries(records).filter((e) => e.kind === 'text').map((e) => e.text)
  assert.deepEqual(texts(claude), ['It maps.'])
  assert.deepEqual(texts(codex), ['Speed.'])
  assert.deepEqual(sideChatEntries(codex).filter((e) => e.kind === 'user').map((e) => e.text), ['Why?'])
})

test('the dock and the tray leave side chats out', () => {
  const rows = [{ runId: 'm1' }, { runId: 'side-1' }, { runId: 'm2' }]
  assert.deepEqual(withoutSideChats(rows, new Set(['side-1'])).map((r) => r.runId), ['m1', 'm2'])
  assert.deepEqual(withoutSideChats(new Map(rows.map((r) => [r.runId, r])).values(), new Set()).length, 3)
})

test('send: refused (Enter too) while a side turn runs or a send is in flight; the text stays in the box', () => {
  const ok = { hasSide: true, text: 'why?', sending: false, sideRunning: false }
  assert.equal(sideChatCanSend(ok), true)
  assert.equal(sideChatCanSend({ ...ok, sideRunning: true }), false)
  assert.equal(sideChatCanSend({ ...ok, sending: true }), false)
  assert.equal(sideChatCanSend({ ...ok, hasSide: false }), false)
  assert.equal(sideChatCanSend({ ...ok, text: '  ' }), false)
})

test('draft after a send: gone once it went out, back in front of anything typed meanwhile when it failed', () => {
  assert.equal(draftAfterSend('why?', true, ''), '')
  assert.equal(draftAfterSend('why?', true, 'next'), 'next')
  assert.equal(draftAfterSend('why?', false, ''), 'why?')
  assert.equal(draftAfterSend('why?', false, 'and'), 'why?\nand')
})

test('a refused open: busy while the main runs waits; busy with the main idle retries once, then shows it', () => {
  assert.equal(sideChatOpenFailure('source_busy', true, false), 'wait')
  // A Rewind cutting the log (a few ms): nothing would wake a wait up.
  assert.equal(sideChatOpenFailure('source_busy', false, false), 'retry')
  assert.equal(sideChatOpenFailure('source_busy', false, true), 'error')
  assert.equal(sideChatOpenFailure('run_trashed', true, false), 'error')
})

test('coming back to a session: a held message goes out when its main turn ended meanwhile', () => {
  const side = { status: 'done', session_id: null }
  assert.equal(sideChatRestore(undefined, 'codex', false), 'fetch')
  assert.equal(sideChatRestore({ side, phase: 'open', held: null }, 'codex', false), 'history')
  assert.equal(sideChatRestore({ side, phase: 'open', held: 'why?' }, 'codex', false), 'send-held')
  assert.equal(sideChatRestore({ side, phase: 'open', held: 'why?' }, 'codex', true), 'history')
  assert.equal(sideChatRestore({ side: null, phase: 'wait', held: null }, 'codex', false), 'open')
  assert.equal(sideChatRestore({ side: null, phase: 'wait', held: null }, 'codex', true), 'none')
  assert.equal(sideChatRestore({ side: null, phase: 'error', held: null }, 'claude', false), 'none')
})

test('wiring: no "finished" notification for a side chat; the panel and a restored session use the rules above', async () => {
  const { readFileSync } = await import('node:fs')
  const src = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
  const notifier = src('../../components/PermissionNotifier.vue')
  const at = notifier.indexOf('async function notifyRunFinished')
  assert.ok(at > 0 && notifier.indexOf('sideChats.ids.has(runId)', at) > at, 'notifyRunFinished skips side chats')
  const panel = src('../../components/sessions/SideChatPanel.vue')
  assert.match(panel, /if \(!sideChatCanSend\(/)
  assert.match(panel, /draftAfterSend\(text, await send\(text\), draft\.value\)/)
  const chat = src('../../components/sessions/useSideChat.ts')
  assert.match(chat, /sideChatRestore\(known,/)
  assert.match(chat, /if \(next === 'send-held'\) await sendHeld\(id\)/)
  assert.match(chat, /sideChatOpenFailure\(e, mainRunning\.value, retried\)/)
  assert.match(chat, /s\.status === 'running' && !live\.isListening\(s\.id\)\) live\.activate\(/)
})
