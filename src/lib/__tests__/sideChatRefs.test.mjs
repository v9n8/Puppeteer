// Unit tests for lib/sideChatRefs.ts (a side chat referenced from its main
// session's composer), and the wiring that uses it.
// Run: node --test src/lib/__tests__/sideChatRefs.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  appendRefToken, canReferenceSideChat, createSideChatRefLoader, draftNamesRun, hasUnresolvedRef, sessionBlocksFor, sideChatRefCount,
  sideChatRefRowText, sideChatRefSources, withSideChats,
} from '../sideChatRefs.ts'
import { findSessionRefs, sessionOf } from '../sessionMentions.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const ref = (id, extra = {}) => ({ id, from: 10, prompt: `Q ${id}`, archived: false, ...extra })
const session = (id, short = id.slice(0, 8)) => ({ id, short, title: `Title ${id}`, archived: false })

test('sideChatRefSources: live tabs first with their current prompt, then listed rows no tab shows', () => {
  const tabs = [
    { side: { id: 'side-open-1', from: 5, prompt: 'typed just now' } },
    { side: null },
    { side: { id: 'side-open-2', from: 7, prompt: null } },
  ]
  const listed = [ref('side-open-1', { prompt: null }), ref('side-closed', { archived: true }), ref('side-untabbed')]
  assert.deepEqual(sideChatRefSources(tabs, listed), [
    { id: 'side-open-1', from: 5, prompt: 'typed just now', archived: false },
    { id: 'side-open-2', from: 7, prompt: null, archived: false },
    ref('side-closed', { archived: true }),
    ref('side-untabbed'),
  ])
  assert.deepEqual(sideChatRefSources([], []), [])
})

test('withSideChats: shorts unique over sessions and side chats, both resolve', () => {
  const sessions = [session('abcdefgh-session'), session('zzzzzzzz-other')]
  const { list } = withSideChats(sessions, [ref('abcdefgh-side')], 'main-run')
  const by = Object.fromEntries(list.map((m) => [m.id, m]))
  assert.equal(by['abcdefgh-session'].short, 'abcdefgh-se')
  assert.equal(by['abcdefgh-side'].short, 'abcdefgh-si')
  assert.equal(by['zzzzzzzz-other'].short, 'zzzzzzzz')
  assert.equal(sessionOf(`session:${by['abcdefgh-side'].short}`, list)?.id, 'abcdefgh-side')
  assert.equal(sessionOf(`session:${by['abcdefgh-session'].short}`, list)?.id, 'abcdefgh-session')
  assert.equal(by['abcdefgh-side'].sideOf, 'main-run')
  assert.equal(by['abcdefgh-side'].title, 'Q abcdefgh-side')
  assert.equal(by['abcdefgh-session'].sideOf, undefined)
})

test('withSideChats: a kept side chat stays a session; offered = open ones with a prompt', () => {
  const sessions = [session('kept0000-1')]
  const sides = [
    ref('kept0000-1'),
    ref('closed00-2', { archived: true }),
    ref('noprompt-3', { prompt: null }),
    ref('imageonly-4', { prompt: '' }),
    ref('open0000-5', { prompt: 'line one\nline two' }),
  ]
  const { list, offered } = withSideChats(sessions, sides, 'main-run')
  assert.equal(list.filter((m) => m.id === 'kept0000-1').length, 1)
  assert.equal(list.find((m) => m.id === 'kept0000-1').sideOf, undefined)
  assert.deepEqual(offered.map((m) => m.id), ['imageonly-4', 'open0000-5'])
  assert.equal(offered[0].title, null)
  assert.equal(offered[1].title, 'line one line two')
  assert.equal(list.find((m) => m.id === 'closed00-2').archived, true)
  // No side chats: the sessions as they were.
  assert.deepEqual(withSideChats(sessions, [], 'main-run'), { list: sessions, offered: [] })
})

test('canReferenceSideChat: once it has a prompt of its own (an image-only one counts)', () => {
  assert.equal(canReferenceSideChat(null), false)
  assert.equal(canReferenceSideChat(undefined), false)
  assert.equal(canReferenceSideChat({ prompt: null }), false)
  assert.equal(canReferenceSideChat({ prompt: '' }), true)
  assert.equal(canReferenceSideChat({ prompt: 'why?' }), true)
})

test('appendRefToken: at the end, one space before, one after; the text is kept', () => {
  assert.equal(appendRefToken('', '@session:x'), '@session:x ')
  assert.equal(appendRefToken('abc', '@session:x'), 'abc @session:x ')
  assert.equal(appendRefToken('abc ', '@session:x'), 'abc @session:x ')
  assert.equal(appendRefToken('abc\n', '@session:x'), 'abc\n@session:x ')
})

test('draftNamesRun: the full id or a prefix, sentence punctuation cut; another id is not it', () => {
  const id = 'abcdefgh-1234-side'
  assert.equal(draftNamesRun(`see @session:${id}`, id), true)
  assert.equal(draftNamesRun('see @session:abcdefgh.', id), true)
  assert.equal(draftNamesRun('see @session:abcdefgh-12, ok', id), true)
  assert.equal(draftNamesRun('see @session:zzzzzzzz', id), false)
  assert.equal(draftNamesRun(`see session:${id}`, id), false)
  assert.equal(draftNamesRun('', id), false)
})

test('sideChatRefCount: only the side chats the draft names', () => {
  const { list } = withSideChats([session('sess0000-1')], [ref('side0000-1'), ref('side1111-2')], 'main-run')
  assert.equal(sideChatRefCount('@session:sess0000 @session:side0000', list), 1)
  assert.equal(sideChatRefCount('@session:side0000 @session:side1111 @session:side0000', list), 2)
  assert.equal(sideChatRefCount('@session:sess0000', list), 0)
  assert.equal(findSessionRefs('@session:side1111', list)[0].sideOf, 'main-run')
})

test('sideChatRefRowText: the title, else untitled; a closed one says so', () => {
  const labels = { untitled: 'New side chat', closed: 'closed' }
  assert.equal(sideChatRefRowText({ id: 'a', short: 'a', title: 'Why slow?', archived: false }, labels), 'Why slow?')
  assert.equal(sideChatRefRowText({ id: 'a', short: 'a', title: null, archived: false }, labels), 'New side chat')
  assert.equal(sideChatRefRowText({ id: 'a', short: 'a', title: 'Why slow?', archived: true }, labels), 'Why slow? · closed')
})

test('withSideChats: the sessions-only part keeps the merged shorts, so a picked session token resolves', () => {
  const { list } = withSideChats([session('abcdefgh-session')], [ref('abcdefgh-side')], 'main-run')
  const [picked] = list.filter((m) => !m.sideOf)
  assert.equal(picked.short, 'abcdefgh-se')
  assert.equal(sessionOf(`session:${picked.short}`, list)?.id, 'abcdefgh-session')
  // The sessions' own shorts would be ambiguous once the side chat joins.
  assert.equal(sessionOf('session:abcdefgh', list), null)
})

test('hasUnresolvedRef: a token the list does not name yet; resolved ones and plain text are fine', () => {
  const list = [session('sess0000-1')]
  assert.equal(hasUnresolvedRef('plain text', list), false)
  assert.equal(hasUnresolvedRef('see @session:sess0000.', list), false)
  assert.equal(hasUnresolvedRef('see @session:side0000-9', list), true)
  assert.equal(hasUnresolvedRef('see @session:sess0000\nand @session:side0000-9,', list), true)
  assert.equal(hasUnresolvedRef('see @session:side0000-9', []), true)
})

const deferred = () => {
  let resolve, reject
  const promise = new Promise((res, rej) => { resolve = res; reject = rej })
  return { promise, resolve, reject }
}

test('createSideChatRefLoader: the newest read wins over a late answer of an older one; a failure warns', async () => {
  const reads = []
  const put = []
  const warned = []
  const loader = createSideChatRefLoader(() => { const d = deferred(); reads.push(d); return d.promise }, (id) => put.push(id), (e) => warned.push(String(e)))
  const a = loader.refresh('a')
  const b = loader.refresh('b')
  reads[1].resolve([])
  await b
  reads[0].resolve([])
  await a
  assert.deepEqual(put, ['b'])
  const c = loader.refresh('c')
  reads[2].reject(new Error('db busy'))
  await c
  assert.deepEqual(warned, ['Error: db busy'])
})

const sideList = (main) => withSideChats([session('sess0000-1')], [ref('side0000-9')], main).list

test('sessionBlocksFor: the composer still on the run and every token resolved: its list, no read', async () => {
  let loads = 0
  const blocks = await sessionBlocksFor('main', 'see @session:side0000', { runId: 'main', list: sideList('main') }, async () => { loads++; return [] })
  assert.equal(loads, 0)
  assert.equal(blocks.length, 1)
  assert.ok(blocks[0].includes('run id side0000-9'))
})

test('sessionBlocksFor: another session on screen since the send began: the blocks of the send\'s run', async () => {
  const asked = []
  const blocks = await sessionBlocksFor(
    'main', 'see @session:side0000',
    { runId: 'other', list: [session('othr0000-1')] },
    async (id) => { asked.push(id); return sideList(id) },
  )
  assert.deepEqual(asked, ['main'])
  assert.ok(blocks[0].startsWith('Referenced side chats:') && blocks[0].includes('run id side0000-9'))
})

test('sessionBlocksFor: a token the shown list lacks (list not loaded, or failed) is read afresh', async () => {
  const asked = []
  const blocks = await sessionBlocksFor(
    'main', 'see @session:side0000',
    { runId: 'main', list: [session('sess0000-1')] },
    async (id) => { asked.push(id); return sideList(id) },
  )
  assert.deepEqual(asked, ['main'])
  assert.ok(blocks[0].includes('run id side0000-9'))
})

test('wiring: only the session composer lists its side chats', () => {
  assert.match(read('../../components/sessions/useRunComposer.ts'), /useComposerMention\(core, \{ composerEl, followUpInput, historyEntries, ownSideChats: true \}\)/)
  const side = read('../../components/sessions/SideChatComposer.vue')
  assert.ok(!side.includes('ownSideChats'))
  assert.match(read('../../components/sessions/useComposerMention.ts'), /useComposerSessionMention\(core, \{ composerEl, followUpInput, ownSideChats: !!deps\.ownSideChats \}\)/)
})

test('wiring: the session mention resolves side chats, drag and drop keeps sessions only, open where the side chat lives', () => {
  const m = read('../../components/sessions/useComposerSessionMention.ts')
  assert.match(m, /const sides = useSideChatRefs\(core, deps\.ownSideChats\)/)
  assert.match(m, /withSideChats\(sessions\.value, sides\.sources\.value, currentRunId\.value \?\? ''\)/)
  assert.match(m, /useComposerSessionDrop\(core, \{\s*composerEl: deps\.composerEl, followUpInput: deps\.followUpInput, sessions: sessionList, blocked:/)
  assert.match(m, /const sessionList = computed\(\(\) => merged\.value\.list\.filter\(\(m\) => !m\.sideOf\)\)/)
  assert.match(m, /matchSessionMentions\(sessionList\.value, query\)/)
  assert.match(m, /sessionOf\(raw, merged\.value\.list\)/)
  assert.match(m, /findSessionRefs\(text, merged\.value\.list\)/)
  // A pop-out asks the main window, which shows it in the side chat's own window (SE-41).
  assert.match(m, /open: \{/)
  assert.match(m, /m\.archived \? toast\.info\(t\('run\.sideChat\.refClosedToast'\)\) : openSideChatRefAnywhere\(mainRunId, m\.id, projectId\.value\)/)
  assert.match(m, /warning: blockedWarning\.value,\s*action: blockedWarning\.value\s*\? \{ label: t\('run\.sessionDrop\.attachSummary'\), run: \(\) => void digest\.attach\(m, fromOf\(m\.id\)\) \}/)
  assert.match(m, /opts\?\.sideChats === false \? merged\.value\.list\.filter\(\(m\) => !m\.sideOf\) : merged\.value\.list/)
  assert.match(m, /if \(deps\.ownSideChats\) onBeforeUnmount\(registerSideChatRefComposer\(\{ runId: \(\) => currentRunId\.value, add: addSideChatRef \}\)\)/)
})

test('wiring: a send builds its blocks for its own run before the running read', () => {
  const composer = read('../../components/sessions/useRunComposer.ts')
  const send = composer.slice(composer.indexOf('async function sendMessage('))
  const blocks = send.indexOf('const refs = await mentionRefs.blocksFor(id, message.text)')
  assert.ok(blocks > 0 && blocks < send.indexOf("outgoingPrompt(message, t('run.attachFileLabel'), refs)"), 'built before the prompt')
  assert.ok(blocks < send.indexOf('const running = isRunningNow('), 'no wait between the running read and the send')
  const mention = read('../../components/sessions/useComposerMention.ts')
  assert.match(mention, /const pr = prMention\.referenceBlocks\(text\)\s*\n\s*return \[\.\.\.pr, \.\.\.await sessionMention\.blocksFor\(runId, text\)\]/)
  const m = read('../../components/sessions/useComposerSessionMention.ts')
  assert.match(m, /sessionBlocksFor\(runId, text, \{ runId: currentRunId\.value, list: merged\.value\.list \}/)
  assert.match(m, /sessionsWithSideChats\(projectSessions\(runsStore\.runMeta\.values\(\), projectOfRun, id\), id, text\)/)
})

test('wiring: a mirrored send leaves side chats out and says so; the queue reads them', () => {
  const mirrored = read('../../components/sessions/useMirroredSend.ts')
  assert.match(mirrored, /if \(deps\.mentionRefs\.sideChatRefCount\(message\.text\)\) toast\.info\(t\('run\.sideChat\.refDroppedOnFork'\)\)/)
  assert.match(mirrored, /deps\.mentionRefs\.referenceBlocks\(message\.text, \{ sideChats: false \}\)/)
  const queue = read('../../composables/useQueueAutoSend.ts')
  assert.match(queue, /referenceBlocks: async \(projectId, text, runId\) =>/)
  assert.match(queue, /await sessionsWithSideChats\(projectSessions\(runsStore\.runMeta\.values\(\), projectId, runId\), runId, text\)/)
  const lib = read('../queueAutoSend.ts')
  // Read before the running / composer checks: nothing waits between them and the send.
  assert.ok(lib.indexOf('await deps.referenceBlocks?.(') < lib.indexOf('if (deps.isRunning(runId))'))
})

test('wiring: the ref row opens its side chat from a button; the actions; the fallback summary', () => {
  const list = read('../../components/sessions/ComposerRefList.vue')
  assert.match(list, /<button\s+v-if="row\.open"[\s\S]*?@click="row\.open\.run\(\)"/)
  assert.match(list, /<span v-else class="truncate" :title="row\.title">/)
  const actions = read('../sideChatRefActions.ts')
  assert.match(actions, /useSideChatsStore\(\)\.reveal\(mainRunId, sideRunId\)/)
  assert.match(actions, /if \(draftNamesRun\(d\.text, sideRunId\)\) return 'already'/)
  assert.match(actions, /drafts\.set\(mainRunId, \{ \.\.\.d, text: appendRefToken\(d\.text, `@session:\$\{sideRunId\}`\) \}\)/)
  const refs = read('../../components/sessions/useSideChatRefs.ts')
  assert.match(refs, /sideChatDigestText\([\s\S]*?t\('run\.sideChat\.addToSessionCut'\)\)/)
  assert.match(refs, /appendDraftQuote\(runId, sideChatQuote\(crypto\.randomUUID\(\), text, m\.id, null\), true\)/)
  assert.match(refs, /toast\.info\(t\('run\.sideChat\.nothingToSummarize'\)\)/)
  assert.match(refs, /watch\(\[currentRunId, tabIds\][\s\S]*?\{ immediate: true \}\)/)
  assert.match(read('../../stores/sideChats.ts'), /invoke<SideChatRef\[\]>\('side_chat_refs', \{ mainRunId \}\)/)
  assert.match(read('../../../src-tauri/src/handlers.rs'), /runs::side_chat::side_chat_refs,/)
})

test('wiring: the `@` popup marks a side chat row', () => {
  const composer = read('../../components/sessions/RunComposer.vue')
  assert.match(composer, /item\.session\.sideOf \? MessagesSquare : MessageSquareText/)
  assert.match(composer, /<span v-if="item\.session\.sideOf"[^>]*>\s*\{\{ t\('run\.sideChat\.title'\) \}\}/)
})
