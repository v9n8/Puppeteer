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
  canSideChat, draftAfterSend, sideChatBlockReason, sideChatCanKeep, sideChatCanSend, sideChatEntries,
  sideChatAskBlock, sideChatAskStep, sideChatContextLost, sideChatErrorKey, sideChatIds,
  sideChatOpenFailure, sideChatOpenStep, sideChatOwnQuote, sideChatQuote, sideChatRestore, sideChatResumeArgs, sideChatSeed, sideChatStep,
  sideChatVisibleEntries,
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

test("a new side chat starts in the main composer's mode: its pick, else the default, as the main chip", () => {
  const mode = (modePick, defaultMode) => sideChatSeed({ ...seedFrom(), modePick, defaultMode }).mode
  assert.equal(mode('auto', 'acceptEdits'), 'auto')
  assert.equal(mode('', 'acceptEdits'), 'acceptEdits')
  assert.equal(mode('bogus', 'acceptEdits'), 'acceptEdits')
  assert.equal(mode('', ''), 'default')
  for (const m of PERMISSION_MODE_CHOICES) assert.equal(mode(m, 'plan'), m)
})

test('refusals map to their own messages; anything else is shown as is', () => {
  assert.equal(sideChatErrorKey('source_busy'), 'run.sideChat.errors.source_busy')
  assert.equal(sideChatErrorKey('fork_worker'), 'run.sideChat.errors.fork_worker')
  assert.equal(sideChatErrorKey('disk full'), null)
})

test('a synced session the CLI went on with elsewhere shows Fork\'s message', () => {
  assert.equal(sideChatErrorKey('continued_elsewhere'), 'mirroredSession.continued.message')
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

test("quote here: an entry quote of the side chat's own message for its own composer, with no origin", () => {
  const anchor = { entryId: 'msg_1', block: 2, start: 3, end: 9 }
  const q = sideChatOwnQuote('q1', 'Use a map here.', 'side-1', anchor, 'why?')
  assert.deepEqual(q, {
    id: 'q1', kind: 'entry', excerpt: 'Use a map here.', run_id: 'side-1', source_entry_id: 'msg_1',
    block_index: 2, start: 3, end: 9, note: 'why?',
  })
  assert.equal('origin' in q, false)
  // A blank note is no note; a missing block is the first one.
  const blank = sideChatOwnQuote('q2', 'x', 'side-1', { entryId: 'msg_1', start: 0, end: 1 }, '  ')
  assert.equal('note' in blank, false)
  assert.equal(blank.block_index, 0)
  // A prompt selection or no anchor: a plain quote.
  assert.deepEqual(sideChatOwnQuote('q3', 'x', 'side-1', { promptAt: 2, start: 0, end: 1 }), { id: 'q3', kind: 'text', excerpt: 'x' })
  assert.deepEqual(sideChatOwnQuote('q4', 'x', 'side-1', null), { id: 'q4', kind: 'text', excerpt: 'x' })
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

test('send: refused (Enter too) while a side turn runs, a send is in flight or a message is held; the text stays in the box', () => {
  const ok = { hasSide: true, text: 'why?', sending: false, sideRunning: false, held: false }
  assert.equal(sideChatCanSend(ok), true)
  assert.equal(sideChatCanSend({ ...ok, sideRunning: true }), false)
  assert.equal(sideChatCanSend({ ...ok, sending: true }), false)
  // A second message would replace the held one (and its images): Send waits for the main turn's end.
  assert.equal(sideChatCanSend({ ...ok, held: true }), false)
  assert.equal(sideChatCanSend({ ...ok, text: '', attachments: 1, held: true }), false)
  assert.equal(sideChatCanSend({ ...ok, hasSide: false }), false)
  assert.equal(sideChatCanSend({ ...ok, text: '  ' }), false)
  // Attachments alone (images, files, quotes) are a message; still not while busy.
  assert.equal(sideChatCanSend({ ...ok, text: '', attachments: 1 }), true)
  assert.equal(sideChatCanSend({ ...ok, text: '', attachments: 0 }), false)
  assert.equal(sideChatCanSend({ ...ok, text: '', attachments: 2, sideRunning: true }), false)
})

test('keep as session: refused while a message waits for the main turn, so it is not dropped unsent', () => {
  assert.equal(sideChatCanKeep(undefined), true)
  assert.equal(sideChatCanKeep(null), true)
  assert.equal(sideChatCanKeep({ held: null }), true)
  assert.equal(sideChatCanKeep({ held: 'why?' }), false)
  assert.equal(sideChatCanKeep({ held: { text: 'why?', prompt: 'why?', images: [] } }), false)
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
  const composer = src('../../components/sessions/SideChatComposer.vue')
  assert.match(composer, /sideRunning: sideTurnBusy\(sideTurnNow\.value\), held: tab\.value\?\.held != null,/)
  assert.match(composer, /if \(!canSendWith\(text\)\) return false/)
  assert.match(composer, /draft\.value = draftAfterSend\(sent\.text, false, draft\.value\)/)
  // Only its own send locks the box: a held message going out in the background does not.
  // (Only "Stop background tasks" waits for a send: SE-55.)
  assert.doesNotMatch(composer, /<textarea[^>]*:disabled="!!tab\?\.sending"/)
  assert.match(composer, /<textarea[^>]*:disabled="submitting"/)
  const chat = src('../../components/sessions/useSideChat.ts')
  // Every tab of a session coming back on screen: a held message goes out, a waiting open goes ahead.
  assert.match(chat, /for \(const at of \[\.\.\.st\.tabs\]\) \{\s*const next = sideChatRestore\(at,/)
  assert.match(chat, /if \(held\) await sendHeld\(id\)/)
  // Keep as session waits while the active tab holds a message for the main turn (SE-13, per tab since SE-08).
  assert.match(chat, /if \(!sideChatCanKeep\(at\)\) \{\s*toast\.error\(t\('run\.sideChat\.keepHeld'\)\)/)
  assert.match(chat, /sideChatOpenFailure\(e, mainRunning\.value, retried\)/)
  // After a webview reload every listed side chat that still runs is listened to again.
  assert.match(chat, /for \(const s of sides\) if \(s\.status === 'running' && !live\.isListening\(s\.id\)\) live\.activate\(/)
  // X hides: only side chats of tabs without a turn are archived (SE-08); a restart restores the rest hidden.
  const hide = chat.slice(chat.indexOf('async function hide('), chat.indexOf('\n  }\n', chat.indexOf('async function hide(')))
  assert.match(hide, /sideChatTabsOnHide\(st\.tabs, st\.activeKey, tabRunning, hasDraft\)/)
  assert.match(hide, /for \(const gone of next\.archive\)/)
  assert.match(hide, /st\.visible = false/)
  assert.match(chat, /store\.restore\(mainRunId, sides, picks\)/)
  const sideStore = src('../../stores/sideChats.ts')
  assert.doesNotMatch(sideStore.slice(sideStore.indexOf('function restore('), sideStore.indexOf('function findTab(')), /visible/)
  assert.match(chat, /registerMenuAction\(SIDE_CHAT_ACTION, \(\) => void show\(\)\)/)
  assert.match(panel, /<aside v-if="state\?\.visible"/)
  assert.match(src('../../components/sessions/SideChatTabs.vue'), /@click="hide"/)
  assert.match(src('../../stores/sideChats.ts'), /sideChatIds\(/)
})

const seedFrom = (over = {}) => ({
  engine: 'claude', model: 'claude-opus-5-5', runModel: 'claude-sonnet-5', effort: 'high',
  claudeAccountId: 'acc-c', codexAccountId: 'acc-x', stylePick: 'terse', modePick: 'auto', defaultMode: 'plan', ...over,
})

test('a new side chat copies what the main composer shows: model, effort, account of its engine, style, mode', () => {
  assert.deepEqual(sideChatSeed(seedFrom()), { model: 'claude-opus-5-5', offModel: '', effort: 'high', account: 'acc-c', style: 'terse', mode: 'auto' })
  assert.equal(sideChatSeed(seedFrom({ engine: 'codex' })).account, 'acc-x')
  // A cold restore has no selection yet: the run's own model.
  assert.equal(sideChatSeed(seedFrom({ model: '' })).model, 'claude-sonnet-5')
  assert.equal(sideChatSeed(seedFrom({ model: '', runModel: null })).model, '')
  // No account pick (null / blank) follows the default; no style pick keeps the row's style.
  assert.equal(sideChatSeed(seedFrom({ claudeAccountId: null })).account, '')
  assert.equal(sideChatSeed(seedFrom({ engine: 'codex', codexAccountId: '  ' })).account, '')
  assert.equal(sideChatSeed(seedFrom({ stylePick: '' })).style, '')
  assert.equal(sideChatSeed(seedFrom({ effort: '' })).effort, '')
  // No mode pick: the project / global default; Codex takes the same mode.
  assert.equal(sideChatSeed(seedFrom({ modePick: '' })).mode, 'plan')
  assert.equal(sideChatSeed(seedFrom({ engine: 'codex' })).mode, 'auto')
})

test('a seed that is off moves to the project default, or the first model on (Claude and Codex)', () => {
  const enabled = { claude: ['claude-sonnet-5', 'claude-haiku-5'], codex: ['gpt-5.5'] }
  const asked = []
  const fallback = (id) => (account) => { asked.push(account); return id }
  // The project default for the side chat's account, when it is on.
  assert.deepEqual(sideChatSeed(seedFrom(), enabled, fallback('claude-haiku-5')),
    { model: 'claude-haiku-5', offModel: 'claude-opus-5-5', effort: 'high', account: 'acc-c', style: 'terse', mode: 'auto' })
  assert.deepEqual(asked, ['acc-c'])
  // No default, or a default that is off too: the first model on.
  assert.equal(sideChatSeed(seedFrom(), enabled, fallback(null)).model, 'claude-sonnet-5')
  assert.equal(sideChatSeed(seedFrom(), enabled, fallback('claude-opus-5-5')).model, 'claude-sonnet-5')
  assert.equal(sideChatSeed(seedFrom(), enabled).model, 'claude-sonnet-5')
  // Nothing on: no model to pick, but the hint still names the one turned off.
  assert.deepEqual(sideChatSeed(seedFrom(), { claude: [], codex: null }), {
    model: '', offModel: 'claude-opus-5-5', effort: 'high', account: 'acc-c', style: 'terse', mode: 'auto',
  })
  // Codex.
  const codex = sideChatSeed(seedFrom({ engine: 'codex', model: 'gpt-5.4' }), enabled, fallback(null))
  assert.equal(codex.model, 'gpt-5.5')
  assert.equal(codex.offModel, 'gpt-5.4')
  assert.equal(sideChatSeed(seedFrom({ engine: 'codex', model: 'gpt-5.4' }), enabled, fallback('gpt-5.5')).account, 'acc-x')
  // Only the run's own model is known (cold restore).
  const cold = sideChatSeed(seedFrom({ model: '', runModel: 'claude-opus-5-5' }), enabled, fallback(null))
  assert.deepEqual([cold.model, cold.offModel], ['claude-sonnet-5', 'claude-opus-5-5'])
})

test('a seed that is on, an alias, none, or no list yet is kept and asks for no default', () => {
  const enabled = { claude: ['claude-sonnet-5'], codex: null }
  const fallback = () => { throw new Error('asked for a default') }
  for (const [over, list, model] of [
    [{ model: 'claude-sonnet-5' }, enabled, 'claude-sonnet-5'],
    [{ model: 'sonnet' }, enabled, 'sonnet'],
    [{ model: '', runModel: null }, enabled, ''],
    [{ engine: 'codex', model: 'gpt-5.4' }, enabled, 'gpt-5.4'],
    [{}, null, 'claude-opus-5-5'],
    [{}, undefined, 'claude-opus-5-5'],
  ]) {
    const seed = sideChatSeed(seedFrom(over), list, fallback)
    assert.deepEqual([seed.model, seed.offModel], [model, ''], JSON.stringify(over))
  }
})

const CLAUDE_LEVELS = ['low', 'medium', 'high', 'xhigh', 'max']
const CODEX_LEVELS = ['low', 'medium', 'high', 'xhigh']
const sidePicks = (over = {}) => ({ mode: 'plan', model: 'claude-haiku-5', effort: 'low', account: '', style: 'terse', ...over })

test('a side turn resumes with the side chat picks; an empty model or style leaves the side run as it is', () => {
  assert.deepEqual(sideChatResumeArgs(sidePicks(), CLAUDE_LEVELS, '', 'why?'), {
    permissionMode: 'plan', model: 'claude-haiku-5', effort: 'low', style: 'terse',
  })
  assert.equal(sideChatResumeArgs(sidePicks({ mode: 'acceptEdits' }), CLAUDE_LEVELS, '', 'x').permissionMode, 'acceptEdits')
  assert.equal(sideChatResumeArgs(sidePicks({ model: '' }), CLAUDE_LEVELS, '', 'x').model, undefined)
  assert.equal(sideChatResumeArgs(sidePicks({ effort: '' }), CLAUDE_LEVELS, '', 'x').effort, undefined)
  assert.equal(sideChatResumeArgs(sidePicks({ effort: 'max' }), CLAUDE_LEVELS, 'high', 'x').effort, 'max')
  assert.equal(sideChatResumeArgs(sidePicks({ effort: 'xhigh' }), CODEX_LEVELS, 'high', 'x').effort, 'xhigh')
  assert.equal(sideChatResumeArgs(sidePicks({ style: '' }), CLAUDE_LEVELS, '', 'x').style, undefined)
  // A slash command takes no style.
  assert.equal(sideChatResumeArgs(sidePicks(), CLAUDE_LEVELS, '', '/compact').style, undefined)
})

test('a side turn sends the effort level its picker shows: the default when the model does not take the pick', () => {
  const OPUS_4_5_LEVELS = ['low', 'medium', 'high', 'xhigh']
  // Codex and a Claude model without `max`: the default level, not the side row's old one.
  assert.equal(sideChatResumeArgs(sidePicks({ effort: 'max' }), CODEX_LEVELS, 'high', 'x').effort, 'high')
  assert.equal(sideChatResumeArgs(sidePicks({ effort: 'max' }), OPUS_4_5_LEVELS, 'high', 'x').effort, 'high')
  // No pick: the default when the model takes it.
  assert.equal(sideChatResumeArgs(sidePicks({ effort: '' }), CLAUDE_LEVELS, 'medium', 'x').effort, 'medium')
  // Neither the pick nor the default is taken, or the model has no effort: the engine decides.
  assert.equal(sideChatResumeArgs(sidePicks({ effort: '' }), CODEX_LEVELS, 'max', 'x').effort, undefined)
  assert.equal(sideChatResumeArgs(sidePicks({ effort: 'max' }), CODEX_LEVELS, 'max', 'x').effort, undefined)
  assert.equal(sideChatResumeArgs(sidePicks({ effort: 'high' }), [], 'high', 'x').effort, undefined)
})

test('wiring: the side chat panel has its own picker, seeded at open, sent on resume, never writing the main session', async () => {
  const { readFileSync } = await import('node:fs')
  const src = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
  const panel = src('../../components/sessions/SideChatPanel.vue')
  // The picker sits in the side chat's composer (SE-10), the panel's bottom, on the active tab's picks.
  const composer = src('../../components/sessions/SideChatComposer.vue')
  assert.match(composer, /<ComposerModelPicker\b/)
  assert.match(composer, /align="right"/)
  assert.match(composer, /\bside-chat\b/)
  assert.match(composer, /useSideChatPicker\(\)/)
  for (const file of [panel, composer]) {
    assert.doesNotMatch(file, /<AppSelect\b/)
    assert.doesNotMatch(file, /run\.sideChat\.mode/)
    assert.doesNotMatch(file, /onPickerClosed|@closed/, 'the panel never opens the picker by open()')
  }
  assert.doesNotMatch(composer, /focusIfLost/, 'the panel never opens the picker by open()')
  // The panel's one focus return hands focus to the main composer when it hides (SE-44), not to a picker.
  assert.deepEqual(panel.match(/focusIfLost\([^\n]*/g), ['focusIfLost(() => composerEl.value)'])
  // One source for the footer picker and the turn: the active tab.
  assert.match(src('../../components/sessions/useSideChatPicker.ts'), /const model = computed\(\(\) => tab\.value\?\.model/)
  const chat = src('../../components/sessions/useSideChat.ts')
  assert.match(chat, /sideChatResumeArgs\(/)
  assert.match(chat, /resumeRun\(s\.id, a\.permissionMode, a\.model, false, a\.effort, a\.style\)/)
  // The tab's own picks and mode go with its turn.
  assert.match(chat, /sideChatResumeArgs\(\s*tab,[\s\S]*?sessionDefaults\.value\.effort,\s*text,?\s*\)/)
  assert.match(chat, /effortLevelsFor\(s\.engine, tab\.model,/)
  // A new tab starts on the main composer's picks; restored / merged tabs too, but keep their side chat's account.
  const made = chat.match(/newSideChatTab\([^\n]*/g) ?? []
  assert.equal(made.length, 1)
  for (const call of made) assert.match(call, /\bpicks\)/, call)
  // Seeded from the main composer unless the caller brings the picks (a /btw forwarded to the side chat window, SE-41).
  assert.match(chat, /function startTab\(mainRunId: string, picks = picksNow\(\)\)/)
  assert.match(chat, /const picks = picksNow\(\)\s*\n\s*pending = store\.list\(mainRunId\)/)
  assert.doesNotMatch(chat, /store\.begin\(/)
  assert.match(chat, /sideChatSeed\(/)
  // The seed is checked against the project's list and falls back to its default (Project › Model).
  assert.match(chat, /const enabled = run \? modelCatalog\.enabledFor\(run\.project_id\) : null/)
  assert.match(chat, /modelCatalog\.defaultModel\(kind, run\?\.project_id, account \|\| accountDefaults\.value\[kind\]\)/)
  assert.match(chat, /\}, enabled, fallback\)/)
  const picker = src('../../components/sessions/useSideChatPicker.ts')
  assert.match(picker, /setRunClaudeAccount\(s\.id,/)
  assert.match(picker, /setRunCodexAccount\(s\.id,/)
  assert.match(picker, /accountMenuRows\(/)
  assert.match(picker, /accountLock\(/)
  // A seed moved off a model that is turned off says so; the user's own pick ends that.
  assert.match(picker, /t\('run\.sideChat\.modelOff', \{ model: off, replacement: model\.value \}\)/)
  assert.match(picker, /tab\.value\.offModel = ''/)
  for (const main of [/pickModel\(/, /\beffortPick\b/, /\bstylePick\b/, /(?<!\.)\bpermissionMode\b/, /handleAccountChange\(/, /\bselectModel\(/]) {
    assert.doesNotMatch(picker, main, String(main))
  }
  // The picker reads and writes the active tab only.
  assert.match(picker, /const \{ tab, side, sideRunning \} = useSideChat\(\)/)
  assert.doesNotMatch(picker, /\bstate\.value\b/)
  const store = src('../../stores/sideChats.ts')
  assert.match(store, /sideChatRestoredTabs\(sides, picks\)/)
})

test('the panel hides the session marks and the init row (Claude); real errors stay', () => {
  const records = [
    '[stderr] --- forked session 80d34de6 into a new session at 2026-12-23T10:00:00Z ---',
    '[stderr] --- resumed session 80d34de6 at 2026-12-23T10:01:00Z ---',
    '[stderr] --- the forked conversation cannot be continued; it starts afresh (earlier context is not available to the agent) ---',
    JSON.stringify({ type: 'system', subtype: 'init', model: 'claude-opus-5-5', tools: ['Read'], session_id: 's1' }),
    '[stderr] Error: boom',
    JSON.stringify({ type: 'user', message: { role: 'user', content: 'What does f do?' } }),
    JSON.stringify({ type: 'assistant', message: { id: 'msg_1', role: 'assistant', content: [{ type: 'text', text: 'It maps.' }] }, parent_tool_use_id: null }),
    JSON.stringify({ type: 'result', subtype: 'success', is_error: false, result: 'It maps.' }),
  ]
  const all = sideChatEntries(records)
  assert.ok(all.some((e) => e.kind === 'system') && all.some((e) => e.kind === 'log'))
  const shown = sideChatVisibleEntries(all)
  assert.equal(shown.some((e) => e.kind === 'system' || e.kind === 'log'), false)
  assert.deepEqual(shown.filter((e) => e.kind === 'error').map((e) => e.text), ['Error: boom'])
  assert.deepEqual(shown.filter((e) => e.kind === 'user').map((e) => e.text), ['What does f do?'])
  assert.deepEqual(shown.filter((e) => e.kind === 'text').map((e) => e.text), ['It maps.'])
})

test('the panel hides the Codex marks and the info notes; a Codex warning stays', () => {
  const records = [
    '[stderr] --- transcript for session t-1 no longer exists; earlier context is not available to the agent ---',
    '[log:info] [codex] codex-cli 0.80.0 at /x/codex',
    '[log:warn] [codex] codex-cli 0.1.0 is older than 0.50.0',
    JSON.stringify({ type: 'system', subtype: 'init', model: 'gpt-5', session_id: 't-2' }),
    JSON.stringify({ type: 'user', message: { role: 'user', content: 'Why?' } }),
    JSON.stringify({ type: 'assistant', message: { id: 'codex-1', role: 'assistant', content: [{ type: 'text', text: 'Speed.' }], phase: 'final_answer' } }),
  ]
  const shown = sideChatVisibleEntries(sideChatEntries(records))
  assert.deepEqual(shown.filter((e) => e.kind === 'log').map((e) => e.level), ['warn'])
  assert.equal(shown.some((e) => e.kind === 'system'), false)
  assert.deepEqual(shown.filter((e) => e.kind === 'user').map((e) => e.text), ['Why?'])
  assert.deepEqual(shown.filter((e) => e.kind === 'text').map((e) => e.text), ['Speed.'])
  // An error-level log that is no mark stays too.
  assert.equal(sideChatVisibleEntries([{ kind: 'log', level: 'error', text: 'x' }]).length, 1)
})

test('the panel never shows the hooks-off notice (the session bar has a chip); other warnings stay', async () => {
  const { HOOKS_OFF_TEXT } = await import('../../../sidecar/run-settings.mjs')
  const records = [
    `[log:warn] ${HOOKS_OFF_TEXT}`,
    JSON.stringify({ type: 'user', message: { role: 'user', content: 'Why?' } }),
    '[log:warn] [codex] codex-cli 0.1.0 is older than 0.50.0',
    `[log:warn] ${HOOKS_OFF_TEXT}`,
  ]
  const shown = sideChatVisibleEntries(sideChatEntries(records))
  assert.deepEqual(shown.filter((e) => e.kind === 'log').map((e) => e.text), ['[codex] codex-cli 0.1.0 is older than 0.50.0'])
  assert.deepEqual(shown.filter((e) => e.kind === 'user').map((e) => e.text), ['Why?'])
})

test('the fixed warning shows when no conversation came over, or the log says the context was lost', () => {
  const turn = JSON.stringify({ type: 'user', message: { role: 'user', content: 'Hi' } })
  const forkLost = '[stderr] --- the forked conversation cannot be continued; it starts afresh (earlier context is not available to the agent) ---'
  const transcriptGone = '[stderr] --- transcript for session t-1 no longer exists; started a new session at 2026-12-24T01:00:00Z (earlier context is not available to the agent) ---'
  assert.equal(sideChatContextLost(false, sideChatEntries([turn])), true)
  assert.equal(sideChatContextLost(true, sideChatEntries([turn])), false)
  // After a restart `conversation` is true again once a turn saved a session id: the mark still tells.
  assert.equal(sideChatContextLost(true, sideChatEntries([forkLost, turn])), true)
  // A later resume whose transcript is gone.
  assert.equal(sideChatContextLost(true, sideChatEntries([turn, transcriptGone])), true)
  // The panel hides those marks (the warning says it), and a plain resumed mark does not warn.
  assert.equal(sideChatVisibleEntries(sideChatEntries([forkLost, transcriptGone])).length, 0)
  assert.equal(sideChatContextLost(true, sideChatEntries(['[stderr] --- resumed session 80d34de6 at 2026-12-23T10:01:00Z ---'])), false)
})

test('the panel keeps the account-switch stop mark, so a stopped answer has its reason', () => {
  const stop = '[stderr] --- session stopped to switch the Claude account (background tasks included); the next message resumes on it ---'
  const shown = sideChatVisibleEntries(sideChatEntries([stop]))
  assert.deepEqual(shown.map((e) => [e.kind, e.level, e.mark]), [['log', 'warn', true]])
  assert.equal(sideChatContextLost(true, sideChatEntries([stop])), false)
})

// The body of `function name(` in useSideChat.ts, up to its closing brace at two spaces.
function bodyOf(chat, head) {
  const start = chat.indexOf(head)
  const end = chat.indexOf('\n  }\n', start)
  assert.ok(start > 0 && end > start, `${head} found`)
  return chat.slice(start, end)
}

test('wiring: a held message goes out once its tab\'s fork returns (back from another session too)', async () => {
  const { readFileSync } = await import('node:fs')
  const chat = readFileSync(new URL('../../components/sessions/useSideChat.ts', import.meta.url), 'utf8')
  const open = bodyOf(chat, 'async function tryOpen(')
  // Only for the session on screen: sendHeld reads its state (coming back sends it otherwise).
  assert.match(open, /now\.phase = 'open'\s*\n(\s*\/\/[^\n]*\n)*\s*if \(now\.held !== null && currentRunId\.value === mainRunId\) await sendHeld\(mainRunId\)/)
})

test('wiring: a failed list keeps no empty panel; a request lists again, and a hidden panel picks up merged side chats', async () => {
  const { readFileSync } = await import('node:fs')
  const chat = readFileSync(new URL('../../components/sessions/useSideChat.ts', import.meta.url), 'utf8')
  // Only a new tab makes a panel; it is reached once the list worked (or from "+" on a shown panel).
  assert.equal(chat.match(/store\.ensure\(/g)?.length, 1)
  assert.match(bodyOf(chat, 'function startTab('), /store\.ensure\(mainRunId\)/)
  const loaded = bodyOf(chat, 'function loaded(')
  assert.match(loaded, /console\.warn\('side chat: listing the open side chats failed', mainRunId, e\)\s*\n\s*return null/)
  assert.match(bodyOf(chat, 'async function loadedOrToast('), /if \(!st\) toast\.error\(t\('run\.sideChat\.errors\.list'\)\)/)
  const panel = bodyOf(chat, 'async function openPanel(')
  assert.match(panel, /const st = await loadedOrToast\(id\)\s*\n\s*if \(!st \|\| currentRunId\.value !== id\) return/)
  assert.match(panel, /if \(known && !st\.visible && sideChatCanRelist\(st\.tabs\)\) await relist\(id, st\)/)
  // newTab says why it made no tab (SE-14): the failed list was reported, a switch is no failure.
  assert.match(bodyOf(chat, 'async function newTab('), /if \(!\(await loadedOrToast\(id\)\)\) return 'reported'\s*\n\s*if \(currentRunId\.value !== id\) return 'skipped'\s*\n\s*return startTab\(id, picks\)\.tab/)
  assert.match(bodyOf(chat, 'async function ask('), /if \(!\(await loadedOrToast\(id\)\) \|\| currentRunId\.value !== id\) return false/)
  // The tabs are compared after the list returns, so two overlapping relists cannot both add one side chat.
  assert.match(bodyOf(chat, 'async function relist('), /const sides = await store\.list\(mainRunId\)\s+const added = sideChatMissingTabs\(st\.tabs, sides, picks\)/)
})

test('wiring: a side chat is archived only by X, the trash, or a fork whose tab is gone', async () => {
  const { readFileSync } = await import('node:fs')
  const chat = readFileSync(new URL('../../components/sessions/useSideChat.ts', import.meta.url), 'utf8')
  const fns = [...chat.matchAll(/^ {2}(?:async )?function (\w+)\(/gm)].map((m) => [m.index, m[1]])
  const owners = [...chat.matchAll(/store\.close\(/g)].map((m) => fns.filter(([at]) => at < m.index).at(-1)?.[1])
  assert.deepEqual([...new Set(owners)].sort(), ['hide', 'trash', 'tryOpen'])
  // A failed archive keeps the tab at its place; a tab without a side chat just goes.
  assert.match(bodyOf(chat, 'async function hide('), /st\.tabs = sideChatTabBack\(st\.tabs, gone, order\)/)
  assert.match(bodyOf(chat, 'async function trash('), /if \(!s\) \{\s*dropTab\(st, key\)\s*\n\s*return true/)
  // The running test's tab is not the i18n `t` of the session.
  assert.doesNotMatch(chat, /function tabRunning\(t\b/)
})

test('wiring: the tab strip is a roving tab list; a tab being made says so, not "Running"', async () => {
  const { readFileSync } = await import('node:fs')
  const tabs = readFileSync(new URL('../../components/sessions/SideChatTabs.vue', import.meta.url), 'utf8')
  assert.match(tabs, /:tabindex="at\.key === tabStop \? 0 : -1"/)
  assert.match(tabs, /@keydown="onKeydown\(\$event, at\.key\)"/)
  assert.match(tabs, /sideChatTabNeighbour\(tabs\.value, key, e\.key === 'ArrowRight' \? 1 : -1\)/)
  assert.match(tabs, /:aria-controls="at\.key === state\?\.activeKey \? SIDE_CHAT_TAB_PANEL_ID : undefined"/)
  assert.match(tabs, /<Spinner v-if="at\.phase === 'opening'"[^>]*t\('run\.sideChat\.opening'\)/)
  assert.match(tabs, /<Spinner v-else-if="tabTurn\(at\) === 'turn'"[^>]*t\('run\.sideChat\.running'\)/)
  // Every tab has a trash: with a side chat it asks; without one it just closes the tab.
  assert.match(tabs, /v-if="trashStep === 'confirm'"/)
  assert.match(tabs, /v-else-if="trashStep === 'drop'"[\s\S]*?run\.sideChat\.closeTab/)
  assert.match(tabs, /sideChatTrashStep\(at\) === 'drop' \|\| await confirm\(/)
  const panel = readFileSync(new URL('../../components/sessions/SideChatPanel.vue', import.meta.url), 'utf8')
  assert.match(panel, /:id="SIDE_CHAT_TAB_PANEL_ID"[^>]*role="tabpanel"[^>]*:aria-labelledby="state\?\.activeKey \? sideChatTabId\(state\.activeKey\) : undefined"/)
  assert.match(tabs, /:id="sideChatTabId\(at\.key\)"/)
})

// `/btw` opens a new tab (SE-08), or shows the panel when empty; it never hides an open one.
test('wiring: ask() makes a new tab or shows the side chat, never toggles, closes or drops it', async () => {
  const { readFileSync } = await import('node:fs')
  const chat = readFileSync(new URL('../../components/sessions/useSideChat.ts', import.meta.url), 'utf8')
  const start = chat.indexOf('async function ask(')
  const end = chat.indexOf('\n  }\n', start)
  assert.ok(start > 0 && end > start, 'ask() found')
  const body = chat.slice(start, end)
  assert.match(body, /if \(!text\) \{\s*await show\(\)/)
  assert.match(body, /startTab\(id, picks\)/)
  assert.match(body, /return sendTo\(now, msg\)/)
  assert.doesNotMatch(body, /\b(toggle|close|hide|trash)\(|store\.drop\(/)
  const open = chat.slice(chat.indexOf('function show('), chat.indexOf('\n  }\n', chat.indexOf('function show(')))
  assert.match(open, /openPanel\('menu'\)/)
  assert.doesNotMatch(open, /\b(toggle|close|hide)\(|store\.drop\(/)
})

// `/btw` from the composer: refused here (message key) before anything is cleared or sent.
test('sideChatAskBlock: the pop-out, no run, and every Fork refusal; null when usable', () => {
  assert.equal(sideChatAskBlock(run(), false), null)
  assert.equal(sideChatAskBlock(run({ engine: 'codex', status: 'running' }), false), null)
  assert.equal(sideChatAskBlock(run(), true), 'run.sideChat.errors.popout')
  assert.equal(sideChatAskBlock(null, false), 'run.sideChat.errors.not_started')
  assert.equal(sideChatAskBlock(run({ engine: 'shell' }), false), 'run.sideChat.errors.engine')
  assert.equal(sideChatAskBlock(run({ role: 'worker' }), false), 'run.sideChat.errors.fork_worker')
  assert.equal(sideChatAskBlock(run({ status: 'fetched' }), false), 'run.sideChat.errors.not_started')
})

test('sideChatAskStep: send, hold for the main turn, busy, or failed', () => {
  const s = (over = {}) => ({ phase: 'open', hasSide: true, held: false, sending: false, sideRunning: false, ...over })
  assert.equal(sideChatAskStep(s()), 'send')
  assert.equal(sideChatAskStep(s({ phase: 'wait', hasSide: false })), 'hold')
  assert.equal(sideChatAskStep(s({ phase: 'opening', hasSide: false })), 'busy')
  assert.equal(sideChatAskStep(s({ held: true })), 'busy')
  assert.equal(sideChatAskStep(s({ sending: true })), 'busy')
  assert.equal(sideChatAskStep(s({ sideRunning: true })), 'busy')
  assert.equal(sideChatAskStep(s({ phase: 'wait', hasSide: false, held: true })), 'busy')
  assert.equal(sideChatAskStep(s({ phase: 'error', hasSide: false })), 'failed')
  assert.equal(sideChatAskStep(s({ phase: null, hasSide: false })), 'failed')
})

test('the Side chat button toggles; the menu (and /btw) opens, shows or focuses, and retries a failed open', () => {
  const side = { id: 's1' }
  for (const from of ['button', 'menu']) {
    assert.equal(sideChatOpenStep(undefined, from), 'begin')
    assert.equal(sideChatOpenStep({ visible: false, side, phase: 'open' }, from), 'show')
  }
  assert.equal(sideChatOpenStep({ visible: true, side, phase: 'open' }, 'button'), 'hide')
  assert.equal(sideChatOpenStep({ visible: true, side, phase: 'open' }, 'menu'), 'focus')
  assert.equal(sideChatOpenStep({ visible: true, side: null, phase: 'wait' }, 'menu'), 'focus')
  assert.equal(sideChatOpenStep({ visible: true, side: null, phase: 'error' }, 'menu'), 'retry')
  assert.equal(sideChatOpenStep({ visible: true, side: null, phase: 'error' }, 'button'), 'hide')
})

// X on the panel and the tabs: sideChatTabs.test.mjs (SE-08).
test('the dock, the tray and notifications skip every side chat, shown or hidden', () => {
  const states = [
    { visible: true, tabs: [{ side: { id: 's1' } }] },
    { visible: false, tabs: [{ side: { id: 's2' } }] },
    { visible: true, tabs: [{ side: null }] },
  ]
  assert.deepEqual([...sideChatIds(states)], ['s1', 's2'])
  assert.equal(sideChatIds([]).size, 0)
})

test('coming back to a session with a hidden side chat: its history loads, a held message still goes out', () => {
  const side = { status: 'done', session_id: null }
  assert.equal(sideChatRestore({ visible: false, side, phase: 'open', held: null }, 'claude', false), 'history')
  assert.equal(sideChatRestore({ visible: false, side, phase: 'open', held: 'why?' }, 'codex', false), 'send-held')
  assert.equal(sideChatRestore({ visible: false, side, phase: 'open', held: 'why?' }, 'codex', true), 'history')
})

test('Add to session: the tab\'s finished turns as one card text, both engines; none finished → null', async () => {
  const { sideChatDigestText } = await import('../sideChat.ts')
  const labels = { question: 'Hỏi', answer: 'Đáp' }
  const rec = (r) => JSON.stringify(r)
  const ask = (text) => rec({ type: 'user', message: { role: 'user', content: text } })
  const claude = [
    rec({ type: 'system', subtype: 'init', session_id: 's', model: 'm', cwd: '/w', tools: ['Read'] }),
    ask('What does f do?'),
    rec({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'Let me read.' }] }, parent_tool_use_id: null }),
    rec({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 't1', name: 'Read', input: { file_path: 'f.ts' } }] }, parent_tool_use_id: null }),
    rec({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't1', content: 'code', is_error: false }] } }),
    rec({ type: 'assistant', message: { id: 'msg_1', role: 'assistant', content: [{ type: 'text', text: 'It maps.' }] }, parent_tool_use_id: null }),
    rec({ type: 'result', subtype: 'success', is_error: false, result: 'It maps.' }),
    ask('And g?'),
    rec({ type: 'assistant', message: { id: 'msg_2', role: 'assistant', content: [{ type: 'text', text: 'It filters.' }] }, parent_tool_use_id: null }),
    rec({ type: 'result', subtype: 'success', is_error: false, result: 'It filters.' }),
    ask('And h?'),
    rec({ type: 'assistant', message: { id: 'msg_3', role: 'assistant', content: [{ type: 'text', text: 'Reading' }] }, parent_tool_use_id: null }),
  ]
  const panel = (records) => sideChatVisibleEntries(sideChatEntries(records))
  assert.equal(
    sideChatDigestText(panel(claude), labels, '… cut'),
    '**Hỏi:** What does f do?\n\n**Đáp:** It maps.\n\n**Hỏi:** And g?\n\n**Đáp:** It filters.',
  )
  const codex = [
    ask('Why?'),
    rec({ type: 'assistant', message: { id: 'c-0', role: 'assistant', content: [{ type: 'text', text: 'Checking.' }], phase: 'commentary' } }),
    rec({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 'c1', name: 'Bash', input: { command: 'ls' } }] } }),
    rec({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'c1', content: 'a', is_error: false }] } }),
    rec({ type: 'assistant', message: { id: 'c-1', role: 'assistant', content: [{ type: 'text', text: 'Speed.' }], phase: 'final_answer' } }),
    rec({ type: 'result' }),
  ]
  assert.equal(sideChatDigestText(panel(codex), labels, '… cut'), '**Hỏi:** Why?\n\n**Đáp:** Speed.')
  // Only a running turn, or nothing yet: nothing to add.
  assert.equal(sideChatDigestText(panel(claude.slice(0, 3)), labels, '… cut'), null)
  assert.equal(sideChatDigestText([], labels, '… cut'), null)
})

test('Add to session: a card over the limit keeps the beginning and ends with the cut note', async () => {
  const { sideChatDigestText } = await import('../sideChat.ts')
  const { QUOTE_EXCERPT_MAX_CHARS } = await import('../quote.ts')
  assert.equal(QUOTE_EXCERPT_MAX_CHARS, 20000)
  const rec = (r) => JSON.stringify(r)
  const records = []
  for (let i = 0; i < 5; i++) {
    records.push(rec({ type: 'user', message: { role: 'user', content: `Q${i}` } }))
    records.push(rec({ type: 'assistant', message: { id: `m${i}`, role: 'assistant', content: [{ type: 'text', text: 'x'.repeat(40) }] }, parent_tool_use_id: null }))
    records.push(rec({ type: 'result', subtype: 'success', is_error: false, result: '' }))
  }
  const note = '… (shortened, see the side chat)'
  const text = sideChatDigestText(sideChatEntries(records), { question: 'Question', answer: 'Answer' }, note, 120)
  assert.ok(text.length <= 120, `${text.length} ≤ 120`)
  assert.ok(text.startsWith('**Question:** Q0'))
  assert.ok(text.endsWith(`\n\n${note}`))
  // Fits → no note.
  const whole = sideChatDigestText(sideChatEntries(records.slice(0, 3)), { question: 'Question', answer: 'Answer' }, note, 120)
  assert.ok(!whole.includes(note))
})

test('wiring: "Add to session" puts a reference to the side chat in the main composer, once, toasts; off before its first prompt', async () => {
  const { readFileSync } = await import('node:fs')
  const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
  const chat = read('../../components/sessions/useSideChat.ts')
  assert.match(chat, /const canAddToSession = computed\(\(\) => canReferenceSideChat\(side\.value\)\)/)
  const add = bodyOf(chat, 'function addToSession(')
  // In whichever window writes the main composer (SE-41); a window that did not answer was toasted.
  assert.match(add, /const added = await win\.referenceToMain\(id, s\.id\)\s*if \(added === 'failed'\) return false\s*if \(added === 'already'\) \{\s*toast\.info\(t\('run\.sideChat\.alreadyInComposer'\)\)/)
  assert.match(add, /toast\.success\(t\('run\.sideChat\.addedToSession'\)\)/)
  // The transcript no longer goes in: no quote card, no digest.
  assert.ok(!/appendDraftQuote|sideChatDigestText/.test(add))
  const tabs = read('../../components/sessions/SideChatTabs.vue')
  assert.match(tabs, /:disabled="!canAddToSession"[\s\S]*?:title="t\('run\.sideChat\.addToSessionHint'\)"[\s\S]*?@click="addToSession"/)
  // Right after the active tab's title, before keep and trash.
  assert.ok(tabs.indexOf('addToSession"') < tabs.indexOf('@click="keep"'))
  const append = read('../quoteAppend.ts')
  assert.match(append, /export function appendDraftQuote\(runId: string, q: DraftQuote, focus = false\)/)
  assert.match(append, /composer\.add\(q\)\s*\n\s*if \(focus\) composer\.focus\?\.\(\)/)
  assert.match(read('../../components/sessions/useRunComposer.ts'), /registerQuoteComposer\(\{ [^}]*add: takeDraftQuote, focus: focusComposer \}\)/)
})
