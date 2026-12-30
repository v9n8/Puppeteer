// Side chat references as chips beside the attachments (SE-46): the draft's
// `sideChats` list (lib/draftSideChats), how drafts, the queue and a returned
// message carry it, and how the chips resolve and build the prompt's block
// (lib/sideChatRefs, lib/sessionMentions).
// Run: node --test src/lib/__tests__/sideChatChips.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  addSideChatChip, removeSideChatChip, sanitizeSideChatIds, sideChatsField,
} from '../draftSideChats.ts'
import { createDraftStorage, isEmptyDraft, sanitizeDraft, saveDrafts } from '../chatDraftStorage.ts'
import { emptyQueue, enqueue, queuedOutgoing, sanitizeQueue } from '../messageQueue.ts'
import { composerEmptyBesides, returnedDraft } from '../steerReturn.ts'
import { sessionReferenceBlocks } from '../sessionMentions.ts'
import {
  hasUnresolvedRef, liftSideChatTokens, sessionBlocksFor, sideChatChips, sideChatRefCount, withSideChats,
} from '../sideChatRefs.ts'

const draft = (text, extra = {}) => ({ text, images: [], files: [], ...extra })
const session = (id, short = id.slice(0, 8)) => ({ id, short, title: `Title ${id}`, archived: false })
const side = (id, extra = {}) => ({ id, from: 10, prompt: `Q ${id}`, archived: false, ...extra })
// One session and two side chats of `main`, shorts unique over all three.
const list = withSideChats([session('sess0000-1')], [side('side0000-9'), side('side1111-9')], 'main', []).list

test('addSideChatChip: added at the end; one already there gives null', () => {
  assert.deepEqual(addSideChatChip([], 'a'), ['a'])
  assert.deepEqual(addSideChatChip(['a'], 'b'), ['a', 'b'])
  assert.equal(addSideChatChip(['a', 'b'], 'a'), null)
  const ids = ['a']
  addSideChatChip(ids, 'b')
  assert.deepEqual(ids, ['a'], 'the list given is not changed')
})

test('removeSideChatChip: only the one named goes, the order stays', () => {
  assert.deepEqual(removeSideChatChip(['a', 'b', 'c'], 'b'), ['a', 'c'])
  assert.deepEqual(removeSideChatChip(['a'], 'x'), ['a'])
})

test('sanitizeSideChatIds: strings only, not empty, first of each kept; [] for anything else', () => {
  assert.deepEqual(sanitizeSideChatIds(['a', 1, '', null, 'b', 'a', { id: 'c' }]), ['a', 'b'])
  assert.deepEqual(sanitizeSideChatIds('a'), [])
  assert.deepEqual(sanitizeSideChatIds(undefined), [])
  assert.deepEqual(sanitizeSideChatIds(null), [])
})

test('sideChatsField: the field only when there are chips', () => {
  assert.deepEqual(sideChatsField(['a']), { sideChats: ['a'] })
  assert.deepEqual(sideChatsField([]), {})
  assert.deepEqual(sideChatsField(undefined), {})
  const ids = ['a']
  assert.notEqual(sideChatsField(ids).sideChats, ids, 'a copy')
})

// ── Drafts ──────────────────────────────────────────────────────────────────

test('a draft holding only chips is not empty and survives a read', () => {
  assert.equal(isEmptyDraft(draft('', { sideChats: ['side-1'] })), false)
  assert.equal(isEmptyDraft(draft('')), true)
  assert.deepEqual(sanitizeDraft(draft('', { sideChats: ['side-1'] })), draft('', { sideChats: ['side-1'] }))
})

test('stored chips are sanitized on read; junk alone leaves no draft', () => {
  assert.deepEqual(sanitizeDraft(draft('hi', { sideChats: ['side-1', 7, '', 'side-1', 'side-2'] })), draft('hi', { sideChats: ['side-1', 'side-2'] }))
  assert.deepEqual(sanitizeDraft(draft('hi', { sideChats: 'side-1' })), draft('hi'))
  assert.deepEqual(sanitizeDraft(draft('hi', { sideChats: [] })), draft('hi'), 'no field for no chips')
  assert.equal(sanitizeDraft(draft('', { sideChats: [3] })), null)
})

test('the images-stripped save keeps the chips, and the draft reads back with them', () => {
  let saved = ''
  const backend = {
    setItem: (_k, v) => { if (v.includes('AAAA')) throw new Error('quota'); saved = v },
    getItem: () => saved,
  }
  const d = draft('see', { images: [{ media_type: 'image/png', data: 'AAAA' }], sideChats: ['side-1'] })
  assert.equal(saveDrafts(backend, 'k', { run: d }), 'textOnly')
  assert.deepEqual(JSON.parse(saved).run.sideChats, ['side-1'])
  assert.deepEqual(createDraftStorage(backend, 'k').read(), { run: draft('see', { sideChats: ['side-1'] }) })
})

// ── Queue and a returned message ────────────────────────────────────────────

test('queue: an item takes a copy of its chips; chips alone are queued; a stored queue keeps them sanitized', () => {
  const ids = ['side-1']
  let q = enqueue(emptyQueue(), 'm1', draft('see', { sideChats: ids }))
  ids.push('side-2')
  assert.deepEqual(q.items[0].draft.sideChats, ['side-1'])
  q = enqueue(q, 'm2', draft('', { sideChats: ['side-3'] }))
  assert.deepEqual(q.items.map((i) => i.id), ['m1', 'm2'])
  assert.deepEqual(sanitizeQueue(JSON.parse(JSON.stringify(q))), q)
  const raw = JSON.parse(JSON.stringify(q))
  raw.items[0].draft.sideChats = ['side-1', 5, 'side-1']
  raw.items[1].draft.sideChats = [false]
  assert.deepEqual(sanitizeQueue(raw).items.map((i) => [i.id, i.draft.sideChats]), [['m1', ['side-1']]])
})

test('queuedOutgoing: the chips go with the message, only when it has any; chips alone send', async () => {
  const read = async () => ''
  const withChips = await queuedOutgoing({ id: 'm1', draft: draft('see', { sideChats: ['side-1'] }) }, read)
  assert.deepEqual(withChips.message, { text: 'see', images: [], filePaths: [], quotes: [], sideChats: ['side-1'] })
  const without = await queuedOutgoing({ id: 'm2', draft: draft('see') }, read)
  assert.equal('sideChats' in without.message, false)
  const chipsOnly = await queuedOutgoing({ id: 'm3', draft: draft('', { sideChats: ['side-1'] }) }, read)
  assert.deepEqual(chipsOnly.message?.sideChats, ['side-1'])
})

test('returnedDraft keeps the chips; composerEmptyBesides ignores the returned message\'s own chips', () => {
  const msg = { text: 'see', images: [], filePaths: [], quotes: [], sideChats: ['side-1'] }
  assert.deepEqual(returnedDraft(msg), { text: 'see', images: [], files: [], quotes: [], sideChats: ['side-1'] })
  assert.equal('sideChats' in returnedDraft({ ...msg, sideChats: [] }), false)
  const empty = { text: '', images: [], files: [], quotes: [] }
  assert.equal(composerEmptyBesides({ ...empty, sideChats: ['side-1'] }, new Set(), new Set(['side-1'])), true)
  assert.equal(composerEmptyBesides({ ...empty, sideChats: ['side-1', 'side-2'] }, new Set(), new Set(['side-1'])), false)
  assert.equal(composerEmptyBesides({ ...empty, sideChats: ['side-2'] }, new Set()), false)
  assert.equal(composerEmptyBesides(empty, new Set()), true)
})

// ── The prompt's block ──────────────────────────────────────────────────────

test('sessionReferenceBlocks: a chip builds the very block its token did', () => {
  assert.deepEqual(sessionReferenceBlocks('fix it', list, ['side0000-9']), sessionReferenceBlocks('fix it @session:side0000', list))
  assert.equal(sessionReferenceBlocks('fix it', list, ['side0000-9'])[0].split('\n').length, 2)
})

test('sessionReferenceBlocks: a chip and its token give one line; chip order first; text sessions kept', () => {
  const [block] = sessionReferenceBlocks('@session:side0000', list, ['side1111-9', 'side0000-9'])
  assert.deepEqual(block.split('\n').slice(1).map((l) => /run id (\S+)\)/.exec(l)[1]), ['side1111-9', 'side0000-9'])
  const both = sessionReferenceBlocks('@session:sess0000', list, ['side0000-9'])
  assert.equal(both.length, 2)
  assert.ok(both[0].startsWith('Referenced sessions') && both[1].startsWith('Referenced side chats:'))
  assert.deepEqual(sessionReferenceBlocks('plain', list), [])
  assert.deepEqual(sessionReferenceBlocks('@session:sess0000', list, []), sessionReferenceBlocks('@session:sess0000', list))
})

test('sessionReferenceBlocks: a kept side chat\'s chip names a session; an unknown one is left out', () => {
  const kept = withSideChats([session('sess0000-1'), session('side0000-9')], [side('side0000-9')], 'main', []).list
  const blocks = sessionReferenceBlocks('', kept, ['side0000-9'])
  assert.equal(blocks.length, 1)
  assert.ok(blocks[0].startsWith('Referenced sessions') && blocks[0].includes('run id side0000-9'))
  assert.deepEqual(sessionReferenceBlocks('', list, ['gone0000-1']), [])
})

test('sideChatRefCount and hasUnresolvedRef count the chips', () => {
  assert.equal(sideChatRefCount('', list, ['side0000-9']), 1)
  assert.equal(sideChatRefCount('@session:side0000', list, ['side0000-9', 'side1111-9']), 2)
  assert.equal(sideChatRefCount('@session:sess0000', list, []), 0)
  assert.equal(hasUnresolvedRef('', list, ['side0000-9']), false)
  assert.equal(hasUnresolvedRef('', list, ['gone0000-1']), true)
  assert.equal(hasUnresolvedRef('plain', list), false)
})

test('sessionBlocksFor: a chip the shown list lacks is read afresh; a resolved one is not', async () => {
  const asked = []
  const load = async (id) => { asked.push(id); return list }
  const shown = { runId: 'main', list: [session('sess0000-1')] }
  const fresh = await sessionBlocksFor('main', 'fix it', shown, load, ['side0000-9'])
  assert.deepEqual(asked, ['main'])
  assert.ok(fresh[0].startsWith('Referenced side chats:') && fresh[0].includes('run id side0000-9'))
  const known = await sessionBlocksFor('main', 'fix it', { runId: 'main', list }, load, ['side0000-9'])
  assert.deepEqual(asked, ['main'])
  assert.deepEqual(known, fresh)
})

// ── Old drafts: tokens become chips ─────────────────────────────────────────

test('liftSideChatTokens: a side chat token leaves the text with one space and becomes a chip', () => {
  assert.deepEqual(liftSideChatTokens('abc @session:side0000-9 ', list), { text: 'abc ', ids: ['side0000-9'] })
  assert.deepEqual(liftSideChatTokens('see @session:side0000 and this', list), { text: 'see and this', ids: ['side0000-9'] })
  assert.deepEqual(liftSideChatTokens('@session:side0000 hi', list), { text: 'hi', ids: ['side0000-9'] })
  assert.deepEqual(liftSideChatTokens('a @session:side0000 b @session:side1111', list), { text: 'a b', ids: ['side0000-9', 'side1111-9'] })
  assert.deepEqual(liftSideChatTokens('x @session:side0000 y @session:side0000-9', list), { text: 'x y', ids: ['side0000-9'] })
})

test('liftSideChatTokens: sessions, unknown tokens, punctuation and line breaks stay as typed', () => {
  assert.deepEqual(liftSideChatTokens('see @session:sess0000 ok', list), { text: 'see @session:sess0000 ok', ids: [] })
  assert.deepEqual(liftSideChatTokens('see @session:zzzz0000 ok', list), { text: 'see @session:zzzz0000 ok', ids: [] })
  assert.deepEqual(liftSideChatTokens('see @session:side0000.', list), { text: 'see.', ids: ['side0000-9'] })
  assert.deepEqual(liftSideChatTokens('one @session:side0000\ntwo', list), { text: 'one\ntwo', ids: ['side0000-9'] })
  assert.deepEqual(liftSideChatTokens('email@session:side0000', list), { text: 'email@session:side0000', ids: [] })
  assert.deepEqual(liftSideChatTokens('', list), { text: '', ids: [] })
})

test('sideChatChips: titles from the list; unknown ids untitled while loading, closed once loaded', () => {
  const closed = withSideChats([], [side('side0000-9', { archived: true, prompt: 'Why slow?' })], 'main', []).list
  assert.deepEqual(sideChatChips(['side0000-9'], closed, true), [{ id: 'side0000-9', title: 'Why slow?', archived: true }])
  assert.deepEqual(sideChatChips(['side1111-9'], list, false), [{ id: 'side1111-9', title: 'Q side1111-9', archived: false }])
  assert.deepEqual(sideChatChips(['gone0000-1'], list, false), [{ id: 'gone0000-1', title: null, archived: false }])
  assert.deepEqual(sideChatChips(['gone0000-1'], list, true), [{ id: 'gone0000-1', title: null, archived: true }])
  const kept = withSideChats([session('side0000-9')], [], 'main', []).list
  assert.deepEqual(sideChatChips(['side0000-9'], kept, true), [{ id: 'side0000-9', title: 'Title side0000-9', archived: true }])
})
