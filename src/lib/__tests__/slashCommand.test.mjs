// RT-02 (#17): a slash command from the session UI ("Compact context") goes out
// on its own, never mixed with the composer draft.
// Run: node --test src/lib/__tests__/slashCommand.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { runInNewContext } from 'node:vm'
import { composerStatus } from '../backgroundTasks.ts'
import {
  SIDE_CHAT_SLASH, codexUnsupportedSlash, ownedSlashTarget, puppeteerOwnedSlash, resumeStyleFor, sideChatSlash, slashCommandAction,
  slashCommandMessage, typedOwnedSlashWins, withSideChatSlash,
} from '../slashCommand.ts'
import { composerEnterAction } from '../composerKeys.ts'
import { pickSlashCommand } from '../slashPalette.ts'
import { composeWithQuotes } from '../quote.ts'
import { sessionSelection } from '../sessionSelection.ts'

test('slashCommandAction: a finished or idle session sends it now', () => {
  for (const status of ['completed', 'failed', 'cancelled', 'idle', 'interrupted']) {
    assert.equal(slashCommandAction(status, false), 'send', status)
  }
})

test('slashCommandAction: a running session queues it behind the turn', () => {
  assert.equal(slashCommandAction('running', false), 'queue')
})

test('slashCommandAction: editing a message or a never-started session blocks it', () => {
  assert.equal(slashCommandAction('completed', true), 'blocked')
  assert.equal(slashCommandAction('running', true), 'blocked')
  assert.equal(slashCommandAction('fetched', false), 'blocked')
})

test('slashCommandMessage: only the command, no quotes, images or files', () => {
  const msg = slashCommandMessage('/compact')
  assert.deepEqual(msg, { text: '/compact', images: [], filePaths: [], quotes: [] })
  // So the prompt the model gets starts with the command (was "> quote\n\n…/compact").
  assert.equal(composeWithQuotes(msg.quotes, msg.text), '/compact')
})

test('sendSlashCommand leaves the draft alone and does not reuse the primary action', () => {
  const src = readFileSync(new URL('../../components/sessions/useRunComposer.ts', import.meta.url), 'utf8')
  const start = src.indexOf('function sendSlashCommand(')
  assert.ok(start > 0)
  const body = src.slice(start, src.indexOf('\n  }\n', start))
  assert.doesNotMatch(body, /followUpInput\.value\s*=/)
  assert.doesNotMatch(body, /draftQuotes\.value\s*=/)
  assert.doesNotMatch(body, /handlePrimaryAction|handleSendFollowUp|handleQueue\(|takePending/)
  assert.match(body, /slashCommandAction\(/)
})

test('the cache chip explains an unavailable saved model and sends after a new pick', () => {
  const chip = readFileSync(new URL('../../components/sessions/CacheExpiryChip.vue', import.meta.url), 'utf8')
  const composer = readFileSync(new URL('../../components/sessions/useRunComposer.ts', import.meta.url), 'utf8')
  const click = chip.match(/^function compact\(\) \{[\s\S]*?^\}/m)[0]
  const send = composer.match(/^  function sendSlashCommand\([\s\S]*?^  \}/m)[0]
  const model = 'claude-opus-5-5'
  const run = { id: 'run', project_id: 'project', status: 'done', engine: 'claude', model: `${model}[1m]`, session_id: 'session' }
  const catalog = { defaultModel: () => model, offered: () => [{ value: model }] }
  const resolve = picks => sessionSelection(run, picks, 'claude', { claude: 'account', codex: null }, catalog)
  let selection = resolve({})
  const unavailable = `Pick another model: ${run.model}`
  const errors = [], sent = []
  let synced = false
  const compact = runInNewContext(`${stripTypeScriptTypes(send)}\n${click}\ncompact`, {
    currentRunId: { value: run.id }, currentStatus: { value: run.status },
    session: { value: undefined }, sendingFollowUp: { value: false }, editingMessage: { value: null },
    queuesOnSend: { value: false }, composerStatus, slashCommandAction, slashCommandMessage,
    picker: { selectionHint: { get value() { return selection.ready ? '' : unavailable } } },
    toast: { error: message => errors.push(message) },
    sendMessage: (id, take) => { if (selection.ready) sent.push([id, take()]) },
    // A session synced from the CLI refuses it (useMirroredSend, with its own notice).
    mirrored: { refusesCommand: () => synced },
  })

  compact()
  assert.deepEqual(errors, [unavailable])
  assert.deepEqual(sent, [])

  selection = resolve({ [run.id]: { engine: 'claude', model } })
  compact()
  assert.deepEqual(errors, [unavailable])
  assert.deepEqual(sent, [[run.id, slashCommandMessage('/compact')]])

  synced = true
  compact()
  assert.equal(sent.length, 1)
})

// BG-05: the turn is over but the Queue still waits on background subagents
// (or on their wake turn): Compact queues like Enter instead of going ahead of
// the waiting chips. With only other tasks left it still sends.
test('sendSlashCommand queues while the queue waits on background agents', () => {
  const composer = readFileSync(new URL('../../components/sessions/useRunComposer.ts', import.meta.url), 'utf8')
  const send = composer.match(/^  function sendSlashCommand\([\s\S]*?^  \}/m)[0]
  const compactWith = (queuesOnSend, tasks) => {
    const sent = [], queued = []
    runInNewContext(`${stripTypeScriptTypes(send)}\nsendSlashCommand('/compact')`, {
      currentRunId: { value: 'run' }, currentStatus: { value: 'running' },
      session: { value: { background: { turnDone: true, tasks } } },
      sendingFollowUp: { value: false }, editingMessage: { value: null }, queuesOnSend: { value: queuesOnSend },
      composerStatus, slashCommandAction, slashCommandMessage,
      picker: { selectionHint: { value: '' } }, toast: { error: () => {} },
      sendMessage: (id, take) => sent.push([id, take()]),
      queueStore: { enqueue: (id, item) => queued.push([id, item.text]) },
      mirrored: { refusesCommand: () => false },
    })
    return { sent, queued }
  }
  const agent = { taskId: 'a1', taskType: 'local_agent', description: 'qa', subagentType: 'g-qa' }
  assert.deepEqual(compactWith(true, [agent]), { sent: [], queued: [['run', '/compact']] })
  const bash = { taskId: 'b1', taskType: 'local_bash', description: 'dev server', subagentType: null }
  assert.deepEqual(compactWith(false, [bash]), { sent: [['run', slashCommandMessage('/compact')]], queued: [] })
})

// FX-18: a changed style is seeded as text before the next message, and text
// before a slash command makes the CLI treat it as chat. So a command's resume
// leaves the style pick for the next message.
test('resumeStyleFor: a slash command sends no style pick; any other message does', () => {
  assert.equal(resumeStyleFor('/compact', 'concise'), undefined)
  assert.equal(resumeStyleFor('/g-commit fix typo', 'concise'), undefined)
  assert.equal(resumeStyleFor('please go on', 'concise'), 'concise')
  assert.equal(resumeStyleFor('go', undefined), undefined)
})

test('the composer resumes with resumeStyleFor', () => {
  const src = readFileSync(new URL('../../components/sessions/useRunComposer.ts', import.meta.url), 'utf8')
  // Its own picks (UX-172): resumeArgsOf, which applies resumeStyleFor to a queued message's style.
  assert.match(src, /: \{ permissionMode: permissionMode\.value \|\| undefined, model: choice\.model, effort, style: resumeStyleFor\(prompt, style\) \}/)
  assert.match(src, /runsStore\.resumeRun\(id, a\.permissionMode, a\.model, override, a\.effort, a\.style\)/)
})

// Codex has app-server calls for /compact and /review only. /init and /clear
// leave its palette, and typed ones get a notice instead of reaching the model.
test('codexUnsupportedSlash: /init and /clear on Codex, nothing else', () => {
  assert.equal(codexUnsupportedSlash('codex', '/init'), 'init')
  assert.equal(codexUnsupportedSlash('codex', '  /clear  '), 'clear')
  assert.equal(codexUnsupportedSlash('codex', '/init now'), 'init')
  for (const text of ['/compact', '/review', '/initialize', '/init-x', 'please /init', '/Init', '']) {
    assert.equal(codexUnsupportedSlash('codex', text), null, text)
  }
  assert.equal(codexUnsupportedSlash('claude', '/init'), null)
  assert.equal(codexUnsupportedSlash(undefined, '/clear'), null)
})

test('the Codex palette seed offers compact and review only; Claude keeps its list', () => {
  const src = readFileSync(new URL('../../stores/liveRuns.ts', import.meta.url), 'utf8')
  assert.match(src, /\n  codex: \['compact', 'review'\],\n/)
  assert.match(src, /\n  claude: \['compact', 'clear', 'context', 'init', 'review', 'security-review', 'usage', 'cost', 'help'\],\n/)
})

test('a typed send and a queued message both check refusedSlash first', () => {
  const composer = readFileSync(new URL('../../components/sessions/useRunComposer.ts', import.meta.url), 'utf8')
  const send = composer.slice(composer.indexOf('async function handleSendFollowUp('))
  assert.match(send.slice(0, send.indexOf('\n  }\n')), /if \(refusedSlash\(text\)\) return\n\s*const quotes/)
  const queue = readFileSync(new URL('../../components/sessions/useComposerQueue.ts', import.meta.url), 'utf8')
  const park = queue.slice(queue.indexOf('function handleQueue('))
  // Before the composer is cleared, so the text stays.
  assert.match(park.slice(0, park.indexOf('\n  }\n')), /if \(refusedSlash\(draft\.text\)\) return\n\s*\/\/ One at a time/)
  assert.match(queue, /codexUnsupportedSlash\(engine, text\)/)
})

// Codex has no /usage either; on Claude it still goes (its output has parts Puppeteer does not show).
test('codexUnsupportedSlash: /usage on Codex too; Claude still sends it', () => {
  assert.equal(codexUnsupportedSlash('codex', '/usage'), 'usage')
  assert.equal(codexUnsupportedSlash('codex', '/usage x'), 'usage')
  assert.equal(codexUnsupportedSlash('claude', '/usage'), null)
  assert.equal(codexUnsupportedSlash('codex', '/usages'), null)
  assert.equal(puppeteerOwnedSlash('/usage'), null)
})

// More Claude commands Codex has no app-server call for: a notice, no model turn.
test('codexUnsupportedSlash: /status, /diff, /mcp, /help, /new on Codex; Claude still sends them', () => {
  for (const name of ['status', 'diff', 'mcp', 'help', 'new']) {
    assert.equal(codexUnsupportedSlash('codex', `/${name}`), name)
    assert.equal(codexUnsupportedSlash('codex', `/${name} x`), name)
    assert.equal(codexUnsupportedSlash('claude', `/${name}`), null)
  }
  for (const text of ['/statusx', '/Status', '/diffs', '/newer']) assert.equal(codexUnsupportedSlash('codex', text), null, text)
  assert.equal(codexUnsupportedSlash('codex', '/init'), 'init')
})

// Puppeteer keeps the session's model and effort and sends them with every launch,
// so /model and /effort open the model picker on either engine instead of reaching it.
test('puppeteerOwnedSlash: /model and /effort, with or without text after', () => {
  assert.equal(puppeteerOwnedSlash('/model'), 'model')
  assert.equal(puppeteerOwnedSlash('/model sonnet'), 'model')
  assert.equal(puppeteerOwnedSlash('  /effort high '), 'effort')
  assert.equal(puppeteerOwnedSlash('/effort'), 'effort')
  for (const text of ['/models', '/Model', 'hãy /model', '/usage', '/model-x', '']) {
    assert.equal(puppeteerOwnedSlash(text), null, text)
  }
})

test('ownedSlashTarget: /effort lands on the effort levels; with none, on the model', () => {
  assert.equal(ownedSlashTarget('model', true), 'model')
  assert.equal(ownedSlashTarget('model', false), 'model')
  assert.equal(ownedSlashTarget('effort', true), 'effort')
  assert.equal(ownedSlashTarget('effort', false), 'model')
})

test('/model and /effort open the model picker before the Codex check, typed or picked', () => {
  const queue = readFileSync(new URL('../../components/sessions/useComposerQueue.ts', import.meta.url), 'utf8')
  const refused = queue.slice(queue.indexOf('function refusedSlash('))
  const body = refused.slice(0, refused.indexOf('\n  }\n'))
  const owned = body.indexOf('puppeteerOwnedSlash(text)')
  assert.ok(owned > 0 && owned < body.indexOf('codexUnsupportedSlash(engine, text)'), body)
  assert.match(body, /if \(openForSlash\(owned\) && fromComposer\) followUpInput\.value = ''\n\s*return true/)
  // Only the command text goes: images, files and quotes stay with the draft.
  assert.doesNotMatch(body, /pendingImages|pendingFiles|draftQuotes/)
  const palette = readFileSync(new URL('../../components/sessions/useComposerSlash.ts', import.meta.url), 'utf8')
  const pick = palette.slice(palette.indexOf('function selectSlash('))
  const pickBody = pick.slice(0, pick.indexOf('\n  }\n'))
  const opens = pickBody.indexOf('openForSlash(owned)')
  assert.ok(opens > 0 && opens < pickBody.indexOf('if (!next) return'), pickBody)
})

// Codex lists no `model` / `effort` row, so a skill or prompt that fuzzy-matches
// the typed word is highlighted; Enter must not swap the command for it.
test('typedOwnedSlashWins: a typed /model or /effort beats another highlighted row', () => {
  assert.equal(typedOwnedSlashWins('/effort', 'skill:effort'), true)
  assert.equal(typedOwnedSlashWins('/model', 'data-modeling'), true)
  assert.equal(typedOwnedSlashWins('/effort high', 'skill:effort'), true)
  assert.equal(typedOwnedSlashWins('/effort', 'effort'), false)
  assert.equal(typedOwnedSlashWins('/model', 'model'), false)
  assert.equal(typedOwnedSlashWins('/eff', 'effort'), false)
  assert.equal(typedOwnedSlashWins('/skill:effort', 'skill:effort'), false)
  assert.equal(typedOwnedSlashWins('/compact', 'compact'), false)
})

/** The real selectSlash of useComposerSlash, on a composer holding `text` (caret at the end). */
function paletteFor(text, { editing = false, opens = true } = {}) {
  const src = readFileSync(new URL('../../components/sessions/useComposerSlash.ts', import.meta.url), 'utf8')
  const pick = src.match(/^  function selectSlash\([\s\S]*?^  \}/m)[0]
  const opened = []
  const followUpInput = { value: text }
  const slashOpen = { value: true }
  const selectSlash = runInNewContext(`${stripTypeScriptTypes(pick)}\nselectSlash`, {
    textAndCaret: () => ({ text: followUpInput.value, caret: followUpInput.value.length }),
    pickSlashCommand, puppeteerOwnedSlash, typedOwnedSlashWins,
    slashQuery: { value: text.slice(1) }, slashOpen, followUpInput, composerEl: { value: null },
    editingMessage: { value: editing ? { runId: 'run' } : null },
    openForSlash: (cmd) => { opened.push(cmd); return opens }, nextTick: (fn) => fn(),
  })
  return { selectSlash, opened, followUpInput, slashOpen }
}

/** The real refusedSlash of useComposerQueue, on a composer holding `draft`; `opens`: what openForSlash answers. */
function refusedFor(draft, opens) {
  const src = readFileSync(new URL('../../components/sessions/useComposerQueue.ts', import.meta.url), 'utf8')
  const fn = src.match(/^  function refusedSlash\([\s\S]*?^  \}/m)[0]
  const opened = []
  const followUpInput = { value: draft }
  const refusedSlash = runInNewContext(`${stripTypeScriptTypes(fn)}\nrefusedSlash`, {
    puppeteerOwnedSlash, codexUnsupportedSlash, sideChatSlash, followUpInput,
    openForSlash: (cmd) => { opened.push(cmd); return opens }, askFromSlash: () => {},
    loadedRunEngine: { value: 'claude' }, currentRun: { value: null }, effectiveEngine: { value: 'claude' },
    toast: { info: () => {} }, t: (key) => key,
  })
  return { refusedSlash, opened, followUpInput }
}

test('a /model the picker cannot take yet (session loading) stays in the composer and never reaches the engine', () => {
  const loading = refusedFor('/model sonnet', false)
  assert.equal(loading.refusedSlash('/model sonnet'), true)
  assert.deepEqual([loading.followUpInput.value, loading.opened], ['/model sonnet', ['model']])
  const ready = refusedFor('/model sonnet', true)
  assert.equal(ready.refusedSlash('/model sonnet'), true)
  assert.deepEqual([ready.followUpInput.value, ready.opened], ['', ['model']])
  // A queued chip's text: the composer's draft is never touched.
  const chip = refusedFor('my draft', true)
  assert.equal(chip.refusedSlash('/effort', false), true)
  assert.equal(chip.followUpInput.value, 'my draft')
  // The palette pick keeps the typed word too while loading.
  const pick = paletteFor('/mo', { opens: false })
  assert.equal(pick.selectSlash('model'), true)
  assert.deepEqual([pick.followUpInput.value, pick.opened], ['/mo', ['model']])
})

test('the palette: Enter on a typed /effort gives way to the send path; a click still inserts the row', () => {
  const key = paletteFor('/effort')
  assert.equal(key.selectSlash('skill:effort', true), false)
  assert.deepEqual([key.followUpInput.value, key.slashOpen.value, key.opened], ['/effort', false, []])
  const click = paletteFor('/effort')
  assert.equal(click.selectSlash('skill:effort'), true)
  assert.deepEqual([click.followUpInput.value, click.opened], ['/skill:effort', []])
  // Its own row (Claude): the pick opens the model picker, as before.
  const own = paletteFor('/eff')
  assert.equal(own.selectSlash('effort', true), true)
  assert.deepEqual([own.followUpInput.value, own.opened], ['', ['effort']])
})

// Editing a sent message keeps the old rules on both paths: a typed /model is
// sent as text, so a picked one is inserted as text too.
test('the palette while editing a sent message: model / effort insert text, no menu', () => {
  const pick = paletteFor('/mo', { editing: true })
  assert.equal(pick.selectSlash('model'), true)
  assert.deepEqual([pick.followUpInput.value, pick.opened], ['/model', []])
  const key = paletteFor('/effort', { editing: true })
  assert.equal(key.selectSlash('skill:effort', true), true)
  assert.deepEqual([key.followUpInput.value, key.opened], ['/skill:effort', []])
})

test('the composer keys: a pick that gives way lets Enter send and Shift+Enter add a newline; Tab only closes', async () => {
  const src = readFileSync(new URL('../../components/sessions/useComposerKeys.ts', import.meta.url), 'utf8')
  const keydown = src.match(/^  function onComposerKeydown\([\s\S]*?^  \}/m)[0]
  const press = (key, taken, shiftKey = false) => {
    const picks = [], sent = []
    let prevented = false
    const onKey = runInNewContext(`${stripTypeScriptTypes(keydown)}\nonComposerKeydown`, {
      isImeKey: () => false, pasteAsFile: { onShortcut: () => false },
      slashOpen: { value: true }, slashItems: { value: ['skill:effort'] }, slashIndex: { value: 0 },
      selectSlash: (cmd, byKey) => { picks.push([cmd, byKey]); return taken },
      mentionOpen: { value: false }, mentionItems: { value: [] }, mentionIndex: { value: 0 }, mentionRefs: { popup: { value: null } },
      composerEnterAction, IS_MAC: true, sendAndNext: { value: false }, isSessionWindow: false,
      turnBusy: { value: false }, editingMessage: { value: null },
      handleQueue: () => sent.push('queue'), handleSendFollowUp: () => sent.push('send'),
    })
    onKey({ key, shiftKey, metaKey: false, ctrlKey: false, altKey: false, isComposing: false, repeat: false, keyCode: 13, preventDefault: () => { prevented = true } })
    return { picks, sent, prevented }
  }
  assert.deepEqual(press('Enter', false), { picks: [['skill:effort', true]], sent: ['send'], prevented: true })
  assert.deepEqual(press('Enter', true), { picks: [['skill:effort', true]], sent: [], prevented: true })
  assert.deepEqual(press('Tab', false), { picks: [['skill:effort', true]], sent: [], prevented: true })
  // Shift+Enter that gives way keeps its default (a newline), as with the palette closed.
  assert.deepEqual(press('Enter', false, true), { picks: [['skill:effort', true]], sent: [], prevented: false })
  assert.deepEqual(press('Enter', true, true), { picks: [['skill:effort', true]], sent: [], prevented: true })
})

test('/model and /effort open the model picker on their part; focus comes back to the composer when it closes', () => {
  const src = readFileSync(new URL('../../components/sessions/useRunSettingsSlash.ts', import.meta.url), 'utf8')
  const fn = src.match(/^export function watchRunSettingsSlash\([\s\S]*?^\}/m)[0].replace(/^export /, '')
  const watchers = []
  const refocused = []
  const watchRunSettingsSlash = runInNewContext(`${stripTypeScriptTypes(fn)}\nwatchRunSettingsSlash`, {
    watch: (source, cb) => watchers.push({ source, cb }), setTimeout: (cb) => cb(),
    ownedSlashTarget, focusIfLost: (target) => refocused.push(target()),
  })
  const request = { value: null }
  const fire = (value) => { for (const w of watchers) if (w.source === request) w.cb(value) }
  const opened = []
  const effortLevels = { value: ['high'] }
  const textarea = { focus: () => {} }
  const onPickerClosed = watchRunSettingsSlash(request, {
    picker: { value: { open: (section) => opened.push(section) } }, effortLevels, composer: { value: textarea },
  })
  fire(null)
  fire({ cmd: 'model' })
  fire({ cmd: 'effort' })
  effortLevels.value = []
  fire({ cmd: 'effort' })
  assert.deepEqual(opened, ['model', 'effort', 'model'])
  // Opened by its own button: the picker gives focus back itself.
  onPickerClosed({ reason: 'esc', via: 'trigger' })
  assert.deepEqual(refocused, [])
  // Opened by a command: once per close.
  onPickerClosed({ reason: 'esc', via: 'api' })
  assert.deepEqual(refocused, [textarea])
  onPickerClosed({ reason: 'effort', via: 'api' })
  assert.equal(refocused.length, 2)
})

test('/model or /effort while the session is still loading: no toast, no request', () => {
  const src = readFileSync(new URL('../../components/sessions/useRunSettingsSlash.ts', import.meta.url), 'utf8')
  const fn = src.match(/^export function useRunSettingsSlash\([\s\S]*?^\}/m)[0].replace(/^export /, '')
  const useRunSettingsSlash = runInNewContext(`${stripTypeScriptTypes(fn)}\nuseRunSettingsSlash`, { shallowRef: (value) => ({ value }) })
  const toasts = []
  const selection = { value: null }
  const core = { t: (key) => key, toast: { info: (msg) => toasts.push(msg) }, selection }
  const levels = { value: ['high'] }
  const { runSettingsSlash, openForSlash } = useRunSettingsSlash(core, levels)
  // The picker cannot open before the selection exists, so nothing says it did.
  assert.equal(openForSlash('model'), false)
  assert.equal(openForSlash('effort'), false)
  assert.deepEqual(toasts, [])
  assert.equal(runSettingsSlash.value, null)
  selection.value = { engine: 'claude', model: 'm' }
  assert.equal(openForSlash('model'), true)
  // The request object comes from the VM's realm: compare its field.
  assert.equal(runSettingsSlash.value?.cmd, 'model')
  levels.value = []
  openForSlash('effort')
  assert.deepEqual(toasts, ['run.slashRunSettings', 'run.slashNoEffort'])
  assert.equal(runSettingsSlash.value?.cmd, 'effort')
})

// `/btw` is Puppeteer's own: the desktop composer hands it to the side chat on either engine.
test('sideChatSlash: /btw with its question, empty when alone; the exact lower-case word only', () => {
  assert.equal(SIDE_CHAT_SLASH, 'btw')
  assert.deepEqual(sideChatSlash('/btw why is CI red?'), { question: 'why is CI red?' })
  assert.deepEqual(sideChatSlash('/btw line one\nline two'), { question: 'line one\nline two' })
  assert.deepEqual(sideChatSlash(' /btw x'), { question: 'x' })
  assert.deepEqual(sideChatSlash('/btw'), { question: '' })
  assert.deepEqual(sideChatSlash('/btw   '), { question: '' })
  for (const text of ['/btwx', '/BTW', 'hỏi /btw', '/btw-x', '', '/model']) assert.equal(sideChatSlash(text), null, text)
  // Not a model picker command.
  assert.equal(puppeteerOwnedSlash('/btw'), null)
  assert.equal(typedOwnedSlashWins('/btw', 'btw'), false)
})

test('withSideChatSlash: btw added once to the palette names', () => {
  assert.deepEqual(withSideChatSlash(['compact', 'model']), ['compact', 'model', 'btw'])
  assert.deepEqual(withSideChatSlash(['btw', 'compact']), ['btw', 'compact'])
  assert.deepEqual(withSideChatSlash([]), ['btw'])
})

test('withSideChatSlash: not listed in a session pop-out window, where it can only fail', () => {
  assert.deepEqual(withSideChatSlash(['compact', 'model'], true), ['compact', 'model'])
  assert.deepEqual(withSideChatSlash([], true), [])
})
