// Unit tests for lib/sentPromptRefs.ts (a sent prompt's reference blocks as chips, SE-48).
// Run: node --test src/lib/__tests__/sentPromptRefs.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { sentPromptBlocks, splitSentRefs } from '../sentPromptRefs.ts'
import { sessionReferenceBlocks } from '../sessionMentions.ts'
import { outgoingPrompt } from '../outgoingPrompt.ts'

const LABELS = ['Attached files:', 'Đính kèm file:']
const SIDE_A = { id: '1f171a28-cfee-4f1b-8753-19ce0910c430', short: '1f171a28', title: 'đã có và sử dụng được opus 5.6 chưa?', archived: false, sideOf: 'main' }
const SIDE_B = { id: 'e8daca5d-4c39-4d6b-8637-39e6247d2646', short: 'e8daca5d', title: 'đang sử dụng model nào?', archived: false, sideOf: 'main' }
const SESSION = { id: '62221808-60f9-46fb-82d7-5d5c438245fe', short: '62221808', title: 'SE-46 side chat reference chips', archived: false }

/** The prompt the composer sends: text, reference blocks from the real builders, files under `label`. */
function sent(text, { sideChats = [], sessions = [], files = [], label = 'Đính kèm file:' } = {}) {
  const list = [...sessions, ...sideChats]
  const typed = [text, ...sessions.map((s) => `@session:${s.short}`)].filter(Boolean).join(' ')
  const blocks = sessionReferenceBlocks(typed, list, sideChats.map((s) => s.id))
  return outgoingPrompt({ text: typed, filePaths: files, quotes: [] }, label, blocks)
}

test('side chats and a file: the typed text, then a side chats group and a files group in prompt order', () => {
  const prompt = sent('Đọc', { sideChats: [SIDE_A, SIDE_B], files: ['/Users/me/paste.txt'] })
  assert.deepEqual(splitSentRefs(prompt, LABELS), {
    text: 'Đọc',
    groups: [
      {
        kind: 'sideChats',
        refs: [
          { runId: SIDE_A.id, title: SIDE_A.title, sideChat: true },
          { runId: SIDE_B.id, title: SIDE_B.title, sideChat: true },
        ],
      },
      { kind: 'files', paths: ['/Users/me/paste.txt'] },
    ],
  })
})

test('only side chats, nothing typed: no text left, one group', () => {
  const prompt = sent('', { sideChats: [SIDE_A] })
  assert.ok(prompt.startsWith('Referenced side chats:\n'))
  assert.deepEqual(splitSentRefs(prompt, LABELS), {
    text: '',
    groups: [{ kind: 'sideChats', refs: [{ runId: SIDE_A.id, title: SIDE_A.title, sideChat: true }] }],
  })
  assert.deepEqual(sentPromptBlocks(prompt, LABELS), [
    { quote: false, text: '', refs: { kind: 'sideChats', refs: [{ runId: SIDE_A.id, title: SIDE_A.title, sideChat: true }] } },
  ])
})

test('a referenced session and a side chat: sessions group before side chats group; the @token stays text', () => {
  const prompt = sent('xem', { sessions: [SESSION], sideChats: [SIDE_B] })
  const { text, groups } = splitSentRefs(prompt, LABELS)
  assert.equal(text, `xem @session:${SESSION.short}`)
  assert.deepEqual(groups.map((g) => g.kind), ['sessions', 'sideChats'])
  assert.deepEqual(groups[0].refs, [{ runId: SESSION.id, title: SESSION.title, sideChat: false }])
})

test('files only, sent in English: one group under any known label, a line ref kept in the path', () => {
  const prompt = sent('look', { files: ['/a/b.ts:12', '/c d/e.md'], label: 'Attached files:' })
  assert.deepEqual(splitSentRefs(prompt, LABELS), { text: 'look', groups: [{ kind: 'files', paths: ['/a/b.ts:12', '/c d/e.md'] }] })
  assert.deepEqual(splitSentRefs(sent('', { files: ['/x'] }), LABELS), { text: '', groups: [{ kind: 'files', paths: ['/x'] }] })
})

test('a block with a line the builders never write stays text', () => {
  const edited = 'hi\n\nReferenced side chats:\n- «a» — a side chat of this session (run id abc). Read it yourself.'
  assert.deepEqual(splitSentRefs(edited, LABELS), { text: edited, groups: [] })
  const files = 'hi\n\nĐính kèm file:\n- `/a`\nmore words'
  assert.deepEqual(splitSentRefs(files, LABELS), { text: files, groups: [] })
  const unknownLabel = 'hi\n\nArchivos adjuntos:\n- `/a`'
  assert.deepEqual(splitSentRefs(unknownLabel, LABELS), { text: unknownLabel, groups: [] })
})

test('a block in the middle of what was typed stays text: only the end is read', () => {
  const block = sessionReferenceBlocks('', [SIDE_A], [SIDE_A.id])[0]
  const text = `before\n\n${block}\n\nafter`
  assert.deepEqual(splitSentRefs(text, LABELS), { text, groups: [] })
})

test('a PR block before the session blocks stays text', () => {
  const pr = 'Referenced pull requests:\n- #12 Fix it'
  const side = sessionReferenceBlocks('', [SIDE_A], [SIDE_A.id])[0]
  const { text, groups } = splitSentRefs(`q\n\n${pr}\n\n${side}`, LABELS)
  assert.equal(text, `q\n\n${pr}`)
  assert.deepEqual(groups.map((g) => g.kind), ['sideChats'])
})

test('sentPromptBlocks: quotes and text as bubbleBlocks, then one block per group', () => {
  const prompt = `> quoted\n\nreply\n\nĐính kèm file:\n- \`/a\`\n- \`/b\``
  assert.deepEqual(sentPromptBlocks(prompt, LABELS), [
    { quote: true, text: 'quoted' },
    { quote: false, text: 'reply' },
    { quote: false, text: '', refs: { kind: 'files', paths: ['/a', '/b'] } },
  ])
})

test('no reference block: the same blocks as before', () => {
  assert.deepEqual(sentPromptBlocks('a\n\nb', LABELS), [{ quote: false, text: 'a\n\nb' }])
})

test('typed text that starts with the files label: the files block at the end is still read', () => {
  const prompt = sent('Đính kèm file:\nxem giúp', { files: ['/a'] })
  assert.deepEqual(splitSentRefs(prompt, LABELS), { text: 'Đính kèm file:\nxem giúp', groups: [{ kind: 'files', paths: ['/a'] }] })
})
