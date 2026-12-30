// Unit tests for lib/sideChatRefs.ts (a side chat referenced from its main
// session's composer), and the wiring that uses it.
// Run: node --test src/lib/__tests__/sideChatRefs.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  canReferenceSideChat, createSideChatRefLoader, hasUnresolvedRef, liftSideChatTokens, sessionBlocksFor, sideChatChips, sideChatRefCount,
  sideChatRefSources, withSideChats,
} from '../sideChatRefs.ts'
import { addSideChatChip } from '../draftSideChats.ts'
import { findSessionRefs, sessionOf } from '../sessionMentions.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const ref = (id, extra = {}) => ({ id, from: 10, prompt: `Q ${id}`, title: null, archived: false, ...extra })
const session = (id, short = id.slice(0, 8)) => ({ id, short, title: `Title ${id}`, archived: false })

test('sideChatRefSources: live tabs first with their current prompt, then listed rows no tab shows', () => {
  const tabs = [
    { side: { id: 'side-open-1', from: 5, prompt: 'typed just now' } },
    { side: null },
    { side: { id: 'side-open-2', from: 7, prompt: null, title: 'Login bug' } },
  ]
  const listed = [ref('side-open-1', { prompt: null }), ref('side-closed', { archived: true }), ref('side-untabbed')]
  assert.deepEqual(sideChatRefSources(tabs, listed), [
    { id: 'side-open-1', from: 5, prompt: 'typed just now', title: null, archived: false },
    { id: 'side-open-2', from: 7, prompt: null, title: 'Login bug', archived: false },
    ref('side-closed', { archived: true }),
    ref('side-untabbed'),
  ])
  assert.deepEqual(sideChatRefSources([], []), [])
})

test('withSideChats: shorts unique over sessions and side chats, both resolve', () => {
  const sessions = [session('abcdefgh-session'), session('zzzzzzzz-other')]
  const { list } = withSideChats(sessions, [ref('abcdefgh-side')], 'main-run', [])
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
  const { list, offered } = withSideChats(sessions, sides, 'main-run', [])
  assert.equal(list.filter((m) => m.id === 'kept0000-1').length, 1)
  assert.equal(list.find((m) => m.id === 'kept0000-1').sideOf, undefined)
  assert.deepEqual(offered.map((m) => m.id), ['imageonly-4', 'open0000-5'])
  assert.equal(offered[0].title, null)
  assert.equal(offered[1].title, 'line one line two')
  assert.equal(list.find((m) => m.id === 'closed00-2').archived, true)
  // No side chats: the sessions as they were.
  assert.deepEqual(withSideChats(sessions, [], 'main-run', []), { list: sessions, offered: [] })
})

test('withSideChats: a named side chat is titled by its name, as its tab (SE-60); offered as before', () => {
  const sides = [
    ref('named000-1', { title: ' Login  bug ' }),
    ref('unnamed0-2', { prompt: 'why so slow?' }),
    ref('namednop-3', { prompt: null, title: 'No turn yet' }),
    ref('namedcls-4', { archived: true, title: 'Slow query' }),
  ]
  const { list, offered } = withSideChats([], sides, 'main-run', [])
  const titles = Object.fromEntries(list.map((m) => [m.id, m.title]))
  assert.deepEqual(titles, {
    'named000-1': 'Login bug', 'unnamed0-2': 'why so slow?', 'namednop-3': 'No turn yet', 'namedcls-4': 'Slow query',
  })
  // Nothing to reference before a turn, named or not; a closed one is not offered.
  assert.deepEqual(offered.map((m) => m.id), ['named000-1', 'unnamed0-2'])
})

test('canReferenceSideChat: once it has a prompt of its own (an image-only one counts)', () => {
  assert.equal(canReferenceSideChat(null), false)
  assert.equal(canReferenceSideChat(undefined), false)
  assert.equal(canReferenceSideChat({ prompt: null }), false)
  assert.equal(canReferenceSideChat({ prompt: '' }), true)
  assert.equal(canReferenceSideChat({ prompt: 'why?' }), true)
})

test('a side chat reference is a chip at the end of the draft\'s list; the text is not touched', () => {
  assert.deepEqual(addSideChatChip([], 'side-x'), ['side-x'])
  assert.deepEqual(addSideChatChip(['side-a'], 'side-x'), ['side-a', 'side-x'])
  assert.equal(addSideChatChip(['side-x'], 'side-x'), null, 'already a chip')
})

test('an old token naming the side chat (full id or a prefix, punctuation cut) becomes its chip; another id stays text', () => {
  const id = 'abcdefgh-1234-side'
  const { list } = withSideChats([], [ref(id)], 'main-run', [])
  assert.deepEqual(liftSideChatTokens(`see @session:${id}`, list), { text: 'see', ids: [id] })
  assert.deepEqual(liftSideChatTokens('see @session:abcdefgh.', list), { text: 'see.', ids: [id] })
  assert.deepEqual(liftSideChatTokens('see @session:abcdefgh-12, ok', list), { text: 'see, ok', ids: [id] })
  assert.deepEqual(liftSideChatTokens('see @session:zzzzzzzz', list), { text: 'see @session:zzzzzzzz', ids: [] })
  assert.deepEqual(liftSideChatTokens(`see session:${id}`, list), { text: `see session:${id}`, ids: [] })
})

test('sideChatRefCount: the side chats the draft names and its chips, each once', () => {
  const { list } = withSideChats([session('sess0000-1')], [ref('side0000-1'), ref('side1111-2')], 'main-run', [])
  assert.equal(sideChatRefCount('@session:sess0000 @session:side0000', list), 1)
  assert.equal(sideChatRefCount('@session:side0000 @session:side1111 @session:side0000', list), 2)
  assert.equal(sideChatRefCount('@session:sess0000', list), 0)
  assert.equal(sideChatRefCount('@session:side0000', list, ['side0000-1', 'side1111-2']), 2)
  assert.equal(findSessionRefs('@session:side1111', list)[0].sideOf, 'main-run')
})

test('sideChatChips: the title (null = untitled); a closed one says so', () => {
  const { list } = withSideChats([], [ref('side0000-1', { prompt: 'Why slow?' }), ref('side1111-2', { prompt: null }), ref('side2222-3', { archived: true, prompt: 'Why slow?' })], 'main-run', [])
  assert.deepEqual(sideChatChips(['side0000-1', 'side1111-2', 'side2222-3'], list, true), [
    { id: 'side0000-1', title: 'Why slow?', archived: false },
    { id: 'side1111-2', title: null, archived: false },
    { id: 'side2222-3', title: 'Why slow?', archived: true },
  ])
})

test('withSideChats: the sessions-only part keeps the merged shorts, so a picked session token resolves', () => {
  const { list } = withSideChats([session('abcdefgh-session')], [ref('abcdefgh-side')], 'main-run', [])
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

const sideList = (main) => withSideChats([session('sess0000-1')], [ref('side0000-9')], main, []).list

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

test('wiring: only the session composer has side chat chips and lists its side chats', () => {
  assert.match(read('../../components/sessions/useRunComposer.ts'), /useComposerMention\(core, \{ composerEl, followUpInput, historyEntries, sideChats: draftSideChats \}\)/)
  const side = read('../../components/sessions/SideChatComposer.vue')
  assert.ok(!side.includes('sideChats:') && !side.includes('ownSideChats'))
  assert.match(read('../../components/sessions/useComposerMention.ts'), /useComposerSessionMention\(core, \{ composerEl, followUpInput, sideChats: deps\.sideChats \?\? null \}\)/)
})

test('wiring: the session mention resolves side chats, drag and drop keeps sessions only, a chip opens where the side chat lives', () => {
  const m = read('../../components/sessions/useComposerSessionMention.ts')
  assert.match(m, /const own = !!deps\.sideChats/)
  assert.match(m, /const sides = useSideChatRefs\(core, own\)/)
  assert.match(m, /withSideChats\(sessions\.value, sides\.sources\.value, currentRunId\.value \?\? '', attachFileLabels\(\)\)/)
  // The titles drop a files block in the label of each loaded language (SE-59).
  assert.match(read('../../components/sessions/useSideChatRefs.ts'), /withSideChats\(sessions, sideChatRefSources\(tabs, listed\), mainRunId, attachFileLabels\(\)\)/)
  assert.match(read('../../components/sessions/SideChatTabs.vue'), /sideChatTabTitle\(at, fileLabels\.value\)/)
  assert.match(m, /useComposerSessionDrop\(core, \{\s*composerEl: deps\.composerEl, followUpInput: deps\.followUpInput, sessions: sessionList, blocked:/)
  assert.match(m, /const sessionList = computed\(\(\) => merged\.value\.list\.filter\(\(m\) => !m\.sideOf\)\)/)
  assert.match(m, /matchSessionMentions\(sessionList\.value, query\)/)
  assert.match(m, /sessionOf\(raw, merged\.value\.list\)/)
  // No row under the textarea for a side chat: it is a chip.
  assert.match(m, /findSessionRefs\(text, merged\.value\.list\)\.filter\(\(s\) => !s\.sideOf\)\.map\(/)
  assert.ok(!m.includes('sideChatRow') && !m.includes('appendRefToken'))
  // A pop-out asks the main window, which shows it in the side chat's own window (SE-41).
  assert.match(m, /m\.archived \? toast\.info\(t\('run\.sideChat\.refClosedToast'\)\) : openSideChatRefAnywhere\(mainRunId, m\.id, projectId\.value\)/)
  assert.match(m, /attach: blockedWarning\.value\s*\? \(\) => void digest\.attach\(\{ id: m\.id, short: m\.id, title: m\.title, archived: m\.archived \}, fromOf\(m\.id\)\)/)
  assert.match(m, /remove: \(\) => \{ chips\.value = removeSideChatChip\(chips\.value, m\.id\) \}/)
  assert.match(m, /label: `@\$\{title\}`/)
  assert.match(m, /m\.archived \? `\$\{title\} · \$\{t\('run\.sideChat\.refClosed'\)\}` : title/)
  assert.match(m, /opts\?\.sideChats === false \? merged\.value\.list\.filter\(\(m\) => !m\.sideOf\) : merged\.value\.list/)
  assert.match(m, /if \(own\) onBeforeUnmount\(registerSideChatRefComposer\(\{ runId: \(\) => currentRunId\.value, add: addSideChatRef \}\)\)/)
  // "Add to session" adds a chip, the text is not touched.
  const add = m.slice(m.indexOf('function addSideChatRef('))
  assert.match(add, /if \(addSideChatChip\(sideRunId\) === 'already'\) return 'already'/)
  assert.ok(!add.slice(0, add.indexOf('\n  }\n')).includes('followUpInput.value ='))
})

test('wiring: the `@` popup adds a side chat as a chip, a session as a token', () => {
  const mention = read('../../components/sessions/useComposerMention.ts')
  const select = mention.slice(mention.indexOf('function selectMention('))
  const branch = select.slice(select.indexOf("if (item.kind === 'session' && item.session.sideOf) {"), select.indexOf('const insert ='))
  assert.ok(branch.length > 0, 'a side chat branch before the token insert')
  assert.match(branch, /followUpInput\.value = before \+ after/)
  assert.match(branch, /sessionMention\.addSideChatChip\(item\.session\.id\)/)
  assert.match(branch, /return\n/)
  assert.match(select, /item\.kind === 'session' \? `\$\{sessionToken\(item\.session\)\} `/)
})

test('wiring: old and pasted side chat tokens become chips, never while typing', () => {
  const lift = read('../../components/sessions/useSideChatTokenLift.ts')
  assert.match(lift, /inputType !== 'insertFromPaste'/)
  assert.match(lift, /watch\(\[currentRunId, loaded\], \(\[id, ok\]\) => \{\s*if \(!id \|\| !ok \|\| lifted\.has\(id\)\) return/)
  assert.match(lift, /liftSideChatTokens\(text, list\.value\)/)
  const m = read('../../components/sessions/useComposerSessionMention.ts')
  assert.match(m, /useSideChatTokenLift\(\{[\s\S]*?loaded: sides\.loaded, currentRunId, addChip: addSideChatChip,/)
  assert.match(read('../../components/sessions/useSideChatRefs.ts'), /const loaded = computed\(\(\) => enabled && !!currentRunId\.value && listed\.value\?\.mainRunId === currentRunId\.value\)/)
})

test('wiring: the chips are part of the draft and leave with the message that took them', () => {
  const composer = read('../../components/sessions/useRunComposer.ts')
  assert.match(composer, /const draftSideChats = ref<string\[\]>\(\[\]\)/)
  const draft = read('../../components/sessions/useComposerDraft.ts')
  assert.match(draft, /draftSideChats\.value = draft\?\.sideChats \?\? \[\]/)
  assert.match(draft, /quotes: draftQuotes\.value,\n\s*sideChats: draftSideChats\.value,\n\s*\}/)
  assert.match(draft, /\[followUpInput, pendingImages, pendingFiles, draftQuotes, draftSideChats\]/)
  assert.match(composer, /\|\| !!draftQuotes\.value\.length \|\| !!draftSideChats\.value\.length/)
  assert.match(composer, /takePendingFilePaths\(\), quotes, sideChats \}\)/)
  assert.match(composer, /draftSideChats\.value = draftSideChats\.value\.filter\(\(s\) => !sideChats\.includes\(s\)\)/)
  assert.match(composer, /useQuotaNotice\(core, chips, runUsageKey, draftQuotes, draftSideChats\)/)
  assert.match(composer, /draftQuotes, draftSideChats, sendMessage,/)
  assert.match(composer, /preflightBudget, returnMessage, draftQuotes, draftSideChats, sendingFollowUp, mentionRefs,/)
  assert.match(read('../../components/sessions/useQuotaNotice.ts'), /useQueueSchedule\(core, chips, draftQuotes, draftSideChats\)/)
  const queue = read('../../components/sessions/useComposerQueue.ts')
  const park = queue.slice(queue.indexOf('function handleQueue('))
  assert.match(park, /sideChats: draftSideChats\.value,/)
  assert.match(park, /draftSideChats\.value = \[\]\n\s*return true/)
})

test('wiring: a send builds its blocks for its own run and chips before the running read', () => {
  const composer = read('../../components/sessions/useRunComposer.ts')
  const send = composer.slice(composer.indexOf('async function sendMessage('))
  const blocks = send.indexOf('const refs = await mentionRefs.blocksFor(id, message.text, message.sideChats)')
  assert.ok(blocks > 0 && blocks < send.indexOf("outgoingPrompt(message, t('run.attachFileLabel'), refs)"), 'built before the prompt')
  assert.ok(blocks < send.indexOf('const running = isRunningNow('), 'no wait between the running read and the send')
  const mention = read('../../components/sessions/useComposerMention.ts')
  assert.match(mention, /const pr = prMention\.referenceBlocks\(text\)\s*\n\s*return \[\.\.\.pr, \.\.\.await sessionMention\.blocksFor\(runId, text, sideChats\)\]/)
  const m = read('../../components/sessions/useComposerSessionMention.ts')
  assert.match(m, /sessionBlocksFor\(runId, text, \{ runId: currentRunId\.value, list: merged\.value\.list \}/)
  assert.match(m, /sessionsWithSideChats\(projectSessions\(runsStore\.runMeta\.values\(\), projectOfRun, id\), id, text, sideChats\)\n\s*\}, sideChats\)/)
})

test('wiring: a mirrored send leaves side chats out and says so; the queue reads its chips', () => {
  const mirrored = read('../../components/sessions/useMirroredSend.ts')
  assert.match(mirrored, /const \{ sideChats, \.\.\.message \} = take\(\)/)
  assert.match(mirrored, /deps\.draftSideChats\.value = \[\]/)
  assert.match(mirrored, /if \(deps\.mentionRefs\.sideChatRefCount\(message\.text, sideChats\)\) toast\.info\(t\('run\.sideChat\.refDroppedOnFork'\)\)/)
  assert.match(mirrored, /deps\.mentionRefs\.referenceBlocks\(message\.text, \{ sideChats: false \}\)/)
  const queue = read('../../composables/useQueueAutoSend.ts')
  assert.match(queue, /referenceBlocks: async \(projectId, text, runId, sideChats = \[\]\) =>/)
  assert.match(queue, /await sessionsWithSideChats\(projectSessions\(runsStore\.runMeta\.values\(\), projectId, runId\), runId, text, sideChats\), sideChats,/)
  const lib = read('../queueAutoSend.ts')
  assert.match(lib, /await deps\.referenceBlocks\?\.\(projectId, message\.text, runId, message\.sideChats\)/)
  // Read before the running / composer checks: nothing waits between them and the send.
  assert.ok(lib.indexOf('await deps.referenceBlocks?.(') < lib.indexOf('if (deps.isRunning(runId))'))
})

test('wiring: no side chat row to click; the actions add a chip; the fallback summary', () => {
  const list = read('../../components/sessions/ComposerRefList.vue')
  assert.ok(!list.includes('row.open'))
  assert.match(list, /<span class="truncate" :title="row\.title">/)
  assert.ok(!read('../../components/sessions/useComposerPrMention.ts').includes('open?:'))
  const actions = read('../sideChatRefActions.ts')
  assert.match(actions, /useSideChatsStore\(\)\.reveal\(mainRunId, sideRunId\)/)
  assert.match(actions, /const next = addSideChatChip\(d\.sideChats \?\? \[\], sideRunId\)\n\s*if \(!next\) return 'already'/)
  assert.match(actions, /drafts\.set\(mainRunId, \{ \.\.\.d, sideChats: next \}\)/)
  assert.ok(!actions.includes('text:'))
  const refs = read('../../components/sessions/useSideChatRefs.ts')
  assert.match(refs, /sideChatDigestText\([\s\S]*?t\('run\.sideChat\.addToSessionCut'\)\)/)
  assert.match(refs, /appendDraftQuote\(runId, sideChatQuote\(crypto\.randomUUID\(\), text, m\.id, null\), true\)/)
  assert.match(refs, /toast\.info\(t\('run\.sideChat\.nothingToSummarize'\)\)/)
  assert.match(refs, /watch\(\[currentRunId, tabIds\][\s\S]*?\{ immediate: true \}\)/)
  assert.match(refs, /if \(!sideChats\.length && !text\.includes\('@session:'\)\) return sessions/)
  assert.match(read('../../stores/sideChats.ts'), /invoke<SideChatRef\[\]>\('side_chat_refs', \{ mainRunId \}\)/)
  assert.match(read('../../../src-tauri/src/handlers.rs'), /runs::side_chat::side_chat_refs,/)
})

test('the chip row: side chat chips beside the file chips, above the prompt card, styled apart', () => {
  const composer = read('../../components/sessions/RunComposer.vue')
  const row = composer.indexOf('<div v-if="pendingFiles.length || sideChatChips.length" class="flex flex-wrap gap-1.5 mb-2">')
  const files = composer.indexOf('v-for="file in pendingFiles"')
  const chips = composer.indexOf('<ComposerSideChatChips :chips="sideChatChips" />')
  assert.ok(row > 0 && row < files && files < chips, 'in the file chips\' row, after them')
  assert.ok(chips < composer.indexOf('ref="sessionDropZone"'), 'above the prompt card')
  assert.match(composer, /sideChatChips, openPrInbox/)
  const fileChip = composer.slice(files, chips)
  assert.match(fileChip, /bg-muted/)
  assert.match(fileChip, /<FileText /)
  assert.match(fileChip, /font-mono/)
  const chip = read('../../components/sessions/ComposerSideChatChips.vue')
  assert.match(chip, /<MessagesSquare /)
  assert.match(chip, /border-primary\/20 bg-primary\/10/)
  assert.ok(!chip.includes('font-mono'))
  assert.match(chip, /@click="chip\.open\(\)"/)
  assert.match(chip, /@click="chip\.remove\(\)"/)
  assert.match(chip, /t\('run\.sideChat\.refRemove'\)/)
  assert.match(chip, /<InfoTip :text="chip\.warning">/)
  assert.match(chip, /v-if="chip\.attach"[\s\S]*?t\('run\.sessionDrop\.attachSummary'\)[\s\S]*?@click="chip\.attach\(\)"/)
  assert.match(chip, /v-if="chip\.closed"[^>]*>· \{\{ t\('run\.sideChat\.refClosed'\) \}\}/)
})

test('wiring: the `@` popup marks a side chat row', () => {
  const composer = read('../../components/sessions/RunComposer.vue')
  assert.match(composer, /item\.session\.sideOf \? MessagesSquare : MessageSquareText/)
  assert.match(composer, /<span v-if="item\.session\.sideOf"[^>]*>\s*\{\{ t\('run\.sideChat\.title'\) \}\}/)
})
