// RT-02 (#17): a slash command from the session UI ("Compact context") goes out
// on its own, never mixed with the composer draft.
// Run: node --test src/lib/__tests__/slashCommand.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { codexUnsupportedSlash, resumeStyleFor, slashCommandAction, slashCommandMessage } from '../slashCommand.ts'
import { composeWithQuotes } from '../quote.ts'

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
  assert.match(src, /runsStore\.resumeRun\([^)]*resumeStyleFor\(prompt, style\)\)/)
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
