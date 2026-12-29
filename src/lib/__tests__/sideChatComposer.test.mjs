// Unit tests for lib/sideChatComposer.ts (the side chat's composer, SE-10).
// Run: node --test src/lib/__tests__/sideChatComposer.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// Siblings imported without an extension (Vite style) resolve to `.ts`.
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
  sideChatDraftKey, sideChatHidesSlash, sideChatSlashAction, sideChatOutgoing, sideChatHeldAfter, sideChatDraftBack,
  sideChatTabDraftKey, sideChatDraftMove, registerSideChatComposer, giveBackSideChatDraft, sideChatDraftIds,
  sideChatOrphanDraftKeys, SIDE_CHAT_DROP_ATTR,
} = await import('../sideChatComposer.ts')
const { composeWithQuotes, fileQuote, quoteInput } = await import('../quote.ts')

const LABEL = 'Attached files:'
const draft = (over = {}) => ({ text: '', images: [], filePaths: [], quotes: [], ...over })

test('a side chat tab drafts under its own key, never a run id the main composer reads', () => {
  assert.equal(sideChatDraftKey('m1'), 'side-chat:m1')
  assert.notEqual(sideChatDraftKey('m1'), 'm1')
  assert.equal(SIDE_CHAT_DROP_ATTR, 'data-side-chat-drop')
})

test('a tab drafts under its side chat id once made (kept across a restart), under its own key while the fork is made', () => {
  const side = { id: 'side-1' }
  assert.equal(sideChatTabDraftKey({ key: 'uuid-1', side: null }), 'side-chat:uuid-1')
  assert.equal(sideChatTabDraftKey({ key: 'uuid-1', side }), 'side-chat:side-1')
  // A tab restored after a restart is keyed by its side chat: the same draft key as before the restart.
  assert.equal(sideChatTabDraftKey({ key: 'side-1', side }), sideChatTabDraftKey({ key: 'uuid-1', side }))
  // The fork returned: the draft typed meanwhile moves to the side chat's key; a restored tab has nothing to move.
  assert.deepEqual(sideChatDraftMove('uuid-1', 'side-1'), { from: 'side-chat:uuid-1', to: 'side-chat:side-1' })
  assert.equal(sideChatDraftMove('side-1', 'side-1'), null)
})

test('drafts of side chats purged with their session go; kept, trashed and in-memory tabs keep theirs', () => {
  const keys = ['run-1', 'side-chat:s1', 'side-chat:s2', 'side-chat:uuid-9', 'side-chat:s3']
  assert.deepEqual(sideChatDraftIds(keys), ['s1', 's2', 'uuid-9', 's3'])
  assert.deepEqual(sideChatDraftIds(['run-1']), [])
  // s1 still a run (any state); uuid-9 a tab forking now; s2 and s3 purged. The main composer's keys are never touched.
  assert.deepEqual(sideChatOrphanDraftKeys(keys, ['s1'], new Set(['uuid-9'])), ['side-chat:s2', 'side-chat:s3'])
  // A purged side chat whose tab is still in memory (the panel not reloaded yet) keeps its draft until the tab goes.
  assert.deepEqual(sideChatOrphanDraftKeys(keys, ['s1'], new Set(['uuid-9', 's2'])), ['side-chat:s3'])
  assert.deepEqual(sideChatOrphanDraftKeys(keys, ['s1', 's2', 's3'], new Set(['uuid-9'])), [])
})

test('the side chat palette hides btw (already here) and model / effort (its picker owns them)', () => {
  for (const name of ['btw', 'model', 'effort']) assert.equal(sideChatHidesSlash(name), true, name)
  for (const name of ['review', 'g-ba', 'skill:x', 'compact', 'models', 'effort-x']) assert.equal(sideChatHidesSlash(name), false, name)
})

test('Send with a typed command: /btw asks here, owned and Codex-unsupported commands are refused, the rest goes as typed', () => {
  assert.deepEqual(sideChatSlashAction('/btw why is this slow?', 'claude'), { kind: 'send', text: 'why is this slow?' })
  assert.deepEqual(sideChatSlashAction('/btw', 'codex'), { kind: 'keep' })
  assert.deepEqual(sideChatSlashAction('/btw   ', 'claude'), { kind: 'keep' })
  assert.deepEqual(sideChatSlashAction('/model opus', 'claude'), { kind: 'refuse', key: 'run.sideChat.ownedSlash', params: { cmd: 'model' } })
  assert.deepEqual(sideChatSlashAction('/effort', 'codex'), { kind: 'refuse', key: 'run.sideChat.ownedSlash', params: { cmd: 'effort' } })
  assert.deepEqual(sideChatSlashAction('/usage', 'codex'), { kind: 'refuse', key: 'run.codexSlashUnsupported', params: { cmd: 'usage' } })
  assert.deepEqual(sideChatSlashAction('/usage', 'claude'), { kind: 'send', text: '/usage' })
  // A /btw question gets the same checks as a typed command.
  assert.deepEqual(sideChatSlashAction('/btw /usage', 'codex'), { kind: 'refuse', key: 'run.codexSlashUnsupported', params: { cmd: 'usage' } })
  assert.deepEqual(sideChatSlashAction('/btw /usage', 'claude'), { kind: 'send', text: '/usage' })
  assert.deepEqual(sideChatSlashAction('/btw /model opus', 'claude'), { kind: 'refuse', key: 'run.sideChat.ownedSlash', params: { cmd: 'model' } })
  assert.deepEqual(sideChatSlashAction('what does /model do?', 'claude'), { kind: 'send', text: 'what does /model do?' })
  assert.deepEqual(sideChatSlashAction('', 'claude'), { kind: 'send', text: '' })
})

test('the outgoing message: text only has no quotes; images go as they are, in order', () => {
  const text = sideChatOutgoing(draft({ text: 'why?' }), LABEL, [], 'set-1')
  assert.deepEqual(text, { text: 'why?', prompt: 'why?', images: [] })
  assert.equal('quotes' in text, false)
  const a = { media_type: 'image/png', data: 'AAA' }
  const b = { media_type: 'image/jpeg', data: 'BBB' }
  const msg = sideChatOutgoing(draft({ text: 'see', images: [a, b] }), LABEL, [], 'set-1')
  assert.equal(msg.images[0], a)
  assert.equal(msg.images[1], b)
  // An image-only message goes out with an empty prompt.
  assert.equal(sideChatOutgoing(draft({ images: [a] }), LABEL, [], 'set-1').prompt, '')
})

test('the outgoing prompt is the main composer\'s: quotes as blockquotes, the text, reference blocks, attached files', () => {
  const q = fileQuote('q1', 'const x = 1', { path: 'src/a.ts', lines: { start: 3, end: 3 } }, 'why this?')
  const msg = sideChatOutgoing(
    draft({ text: 'explain', filePaths: ['/p/a.log', '/p/b.txt'], quotes: [q] }), LABEL, ['PR #7: owner/repo'], 'set-1',
  )
  const body = `${composeWithQuotes([q], 'explain')}\n\nPR #7: owner/repo`
  assert.equal(msg.prompt, `${body}\n\n${LABEL}\n- \`/p/a.log\`\n- \`/p/b.txt\``)
  assert.equal(msg.text, 'explain')
  assert.deepEqual(msg.quotes, { set: 'set-1', items: [quoteInput(q)] })
  assert.equal(sideChatOutgoing(draft({ filePaths: ['/p/a.log'] }), LABEL, [], 's').prompt, `${LABEL}\n- \`/p/a.log\``)
})

test('a held message once its send settled: gone when it went out, kept whole (images too) when it did not', () => {
  const img = { media_type: 'image/png', data: 'AAA' }
  const sent = { text: 'why?', prompt: 'why?', images: [img] }
  const other = { text: 'next', prompt: 'next', images: [] }
  assert.equal(sideChatHeldAfter(sent, true, null), null)
  assert.equal(sideChatHeldAfter(sent, true, other), other)
  assert.equal(sideChatHeldAfter(sent, false, null), sent)
  assert.equal(sideChatHeldAfter(sent, false, null).images[0], img)
  assert.equal(sideChatHeldAfter(sent, false, other), other)
})

test('a send that failed after its composer went away: the whole message back in front of the stored draft', () => {
  const img = { media_type: 'image/png', data: 'AAA' }
  const old = { media_type: 'image/jpeg', data: 'BBB' }
  const q = fileQuote('q1', 'const x = 1', { path: 'src/a.ts' })
  const q2 = fileQuote('q2', 'let y', { path: 'src/b.ts' })
  const sent = { text: '/btw why?', images: [img], filePaths: ['/p/a.log', 'C:\\p\\b.txt'], quotes: [q] }
  // The usual case: the composer had saved the emptied draft.
  assert.deepEqual(sideChatDraftBack({ text: '', images: [], files: [] }, sent), {
    text: '/btw why?',
    images: [img],
    files: [{ name: 'a.log', path: '/p/a.log' }, { name: 'b.txt', path: 'C:\\p\\b.txt' }],
    quotes: [q],
  })
  // Something stored meanwhile stays, after the message; a file in both is listed once.
  const stored = { text: 'and?', images: [old], files: [{ name: 'a.log', path: '/p/a.log' }, { name: 'c', path: '/p/c' }], quotes: [q2] }
  const back = sideChatDraftBack(stored, sent)
  assert.equal(back.text, '/btw why?\nand?')
  assert.deepEqual(back.images, [img, old])
  assert.deepEqual(back.files.map((f) => f.path), ['/p/a.log', 'C:\\p\\b.txt', '/p/c'])
  assert.deepEqual(back.quotes, [q, q2])
  // No quotes on either side: none in the draft.
  assert.equal('quotes' in sideChatDraftBack({ text: '', images: [], files: [] }, { ...sent, quotes: [] }), false)
})

test('a failed send comes back once: to the composer on screen for its tab, else to the stored draft', () => {
  const memory = new Map()
  const store = {
    get: (key) => memory.get(key) ?? { text: '', images: [], files: [] },
    set: (key, d) => memory.set(key, d),
  }
  const sent = { text: 'why?', images: [{ media_type: 'image/png', data: 'AAA' }], filePaths: ['/p/a.log'], quotes: [] }
  const restored = []
  const sender = registerSideChatComposer({ key: () => 'side-chat:s1', restore: (d) => restored.push(['sender', d]) })
  // Still on screen: back into it, the store untouched (its own watch saves it).
  assert.equal(giveBackSideChatDraft('side-chat:s1', sent, store), 'composer')
  assert.deepEqual(restored, [['sender', sent]])
  assert.equal(memory.size, 0)
  // Switched away mid-send: no composer for the tab, so the stored draft.
  sender()
  assert.equal(giveBackSideChatDraft('side-chat:s1', sent, store), 'store')
  assert.equal(memory.get('side-chat:s1').text, 'why?')
  memory.clear()
  // Back on the tab before the send failed: the new composer (which loaded the emptied draft) gets it,
  // not the store, so its next keystroke cannot write over the message.
  const next = registerSideChatComposer({ key: () => 'side-chat:s1', restore: (d) => restored.push(['next', d]) })
  const other = registerSideChatComposer({ key: () => 'side-chat:s2', restore: (d) => restored.push(['other', d]) })
  assert.equal(giveBackSideChatDraft('side-chat:s1', sent, store), 'composer')
  assert.deepEqual(restored.at(-1), ['next', sent])
  assert.equal(memory.size, 0)
  assert.equal(restored.some(([who]) => who === 'other'), false)
  next()
  other()
})

test('wiring: the panel holds only the composer; sends carry images and quotes; drafts, drops and held messages follow the rules above', async () => {
  const { readFileSync } = await import('node:fs')
  const src = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
  const panel = src('../../components/sessions/SideChatPanel.vue')
  // One composer per tab, keyed by the tab: its draft key may follow the fork without a remount.
  assert.match(panel, /<SideChatComposer v-if="tab" :key="tab\.key" :draft-key="draftKey" \/>/)
  assert.match(panel, /sideChatTabDraftKey\(tab\.value\)/)
  assert.doesNotMatch(panel, /<textarea\b/)
  assert.match(panel, new RegExp(`<aside [^>]*\\b${SIDE_CHAT_DROP_ATTR}\\b`))
  const composer = src('../../components/sessions/SideChatComposer.vue')
  assert.doesNotMatch(composer, /<style\b/)
  assert.match(composer, /useComposerKeys\(\{ \.\.\.session, isSessionWindow: true \}/)
  assert.match(composer, /slash\.slashItems\.value\.filter\(\(name\) => !sideChatHidesSlash\(name\)\)/)
  assert.match(composer, /slash\.slashRows\.value\.filter\(\(row\) => !sideChatHidesSlash\(row\.name\)\)/)
  assert.match(composer, /sideChatSlashAction\(text, engine\.value\)/)
  assert.match(composer, /registerQuoteComposer\(\{\s*runId: \(\) => props\.draftKey/)
  assert.match(composer, /drafts\.set\(props\.draftKey,/)
  // A failed send goes to this tab's composer on screen, else its stored draft.
  assert.match(composer, /if \(!ok\) giveBackSideChatDraft\(key, \{ text, images, filePaths, quotes \}, drafts\)/)
  assert.match(composer, /registerSideChatComposer\(\{ key: \(\) => props\.draftKey, restore: restoreSent \}\)/)
  // The height cap follows panel resizes; a side turn's end refreshes the `@` file list.
  assert.match(composer, /panelObserver\.observe\(panel\)/)
  assert.match(composer, /if \(sideTurnSettled\(was, now\)\) void mention\.ensureProjectFiles\(true\)/)
  assert.match(composer, /overSideChat\(x, y\)/)
  const chat = src('../../components/sessions/useSideChat.ts')
  assert.match(chat, /live\.pushUser\(s\.id, s\.project_id, text, msg\.images\)/)
  assert.match(chat, /sendUserMessage\(s\.id, text, msg\.images, undefined, msg\.quotes\)/)
  assert.match(chat, /at\.held = sideChatHeldAfter\(msg, await deliver\(at, msg\), at\.held\)/)
  // A second Send never replaces a held message.
  assert.match(chat, /held: tab\.held !== null,/)
  // The draft follows the fork, and goes with its tab (trash, Open as new session, archive on hide).
  assert.match(chat, /const move = sideChatDraftMove\(now\.key, s\.id\)[\s\S]*?now\.side = s/)
  assert.match(chat, /function dropTab\([^)]*\) \{[\s\S]*?drafts\.clear\(sideChatTabDraftKey\(gone\)\)/)
  assert.match(chat, /if \(archived\) drafts\.clear\(sideChatTabDraftKey\(gone\)\)/)
  assert.match(chat, /if \(!gone\.side && !next\.tabs\.includes\(gone\)\) drafts\.clear\(sideChatTabDraftKey\(gone\)\)/)
  // Hide keeps a never-run tab holding a draft; drafts of purged side chats are swept at start and on Trash changes.
  assert.match(chat, /sideChatTabsOnHide\(st\.tabs, st\.activeKey, tabRunning, hasDraft\)/)
  assert.match(chat, /return sideChatTabDraftKey\(at\) in drafts\.drafts/)
  assert.match(chat, /const existing = await store\.existing\(ids\)/)
  assert.match(chat, /for \(const key of sideChatOrphanDraftKeys\(keys, existing, live\)\) drafts\.clear\(key\)/)
  assert.match(chat, /listen\(EVT_TRASH_CHANGED, \(\) => void sweepDrafts\(\)\)/)
  assert.match(src('../../stores/sideChats.ts'), /invoke<string\[\]>\('side_chat_existing', \{ ids \}\)/)
  assert.match(src('../../../src-tauri/src/handlers.rs'), /runs::side_chat::side_chat_existing,/)
  // /btw and the tab title: the text as typed.
  assert.match(chat, /if \(named\) s\.prompt = msg\.text/)
  assert.match(chat, /const msg = \{ text, prompt: text, images: \[\] \}/)
  assert.match(src('../../components/sessions/useRunSession.ts'), /treeDropTargetAt\(x, y\) !== null \|\| overSideChat\(x, y\)/)
})

test('no key hint beside Send: the keys are in the Send button\'s hover text', async () => {
  const { readFileSync } = await import('node:fs')
  const composer = readFileSync(new URL('../../components/sessions/SideChatComposer.vue', import.meta.url), 'utf8')
  assert.doesNotMatch(composer, /⏎/)
  assert.equal(composer.match(/t\('run\.sideChat\.keysHint'\)/g)?.length, 1)
  assert.match(composer, /<Button\s+v-else\s+class="shrink-0"\s+:title="sideTurnNow === 'waiting' \? t\('run\.sendNowTitle'\) : t\('run\.sideChat\.keysHint'\)"\s+:disabled="!canSend"\s+@click="submit"\s*>/)
})
