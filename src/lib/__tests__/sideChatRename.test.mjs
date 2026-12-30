// Unit and source tests for renaming a side chat (SE-60): the shown title
// (the user's name, else the first prompt's title), what a save stores, and
// the wiring of the title line, the ⋯ menu and the store.
// Run: node --test src/lib/__tests__/sideChatRename.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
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
const { sideChatAutoTitle, sideChatNameDraft, sideChatRenameChanges, sideChatTabTitle } = await import('../sideChat.ts')
const { sideChatDisplayTitle, sideChatNameInput } = await import('../sideChatPromptTitle.ts')
const { outgoingPrompt } = await import('../outgoingPrompt.ts')

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const FILES = JSON.parse(read('../../i18n/locales/en/run.json')).attachFileLabel
// A first prompt of only a quote, as the side chat composer sends it (lib/outgoingPrompt).
const quoteOnly = outgoingPrompt({ text: '', filePaths: [], quotes: [{ id: 'q', kind: 'text', excerpt: 'Encrypted data is stored on both devices' }] }, FILES, [])
const tabOf = (title, prompt, held = null) => ({ side: { id: 's', title, prompt }, held })

test('shown title: the name on one line, else the first prompt\'s title, else none', () => {
  assert.equal(sideChatDisplayTitle('  Login \t bug  ', 'why?', []), 'Login bug')
  assert.equal(sideChatDisplayTitle(null, 'why\n is it slow? ', []), 'why is it slow?')
  assert.equal(sideChatDisplayTitle('   ', 'why?', []), 'why?')
  assert.equal(sideChatDisplayTitle(undefined, null, []), null)
  assert.equal(sideChatDisplayTitle(null, '', []), null)
  // A quote-only first prompt still gives its excerpt (SE-59) while the side chat is unnamed.
  assert.equal(sideChatDisplayTitle(null, quoteOnly, [FILES]), 'Encrypted data is stored on both devices')
  assert.equal(sideChatDisplayTitle('Crypto', quoteOnly, [FILES]), 'Crypto')
})

test('a save stores what rename_run stores: trimmed, blank = no name', () => {
  assert.equal(sideChatNameInput('  a  '), 'a')
  assert.equal(sideChatNameInput('a  b'), 'a  b')
  assert.equal(sideChatNameInput('   '), null)
  assert.equal(sideChatNameInput(''), null)
  // Rust trims Unicode White_Space: U+0085 goes, U+FEFF stays.
  assert.equal(sideChatNameInput('\u0085x\u0085'), 'x')
  assert.equal(sideChatNameInput('\uFEFF'), '\uFEFF')
})

test('the field starts with the name, else the title the tab shows, never the placeholder', () => {
  assert.equal(sideChatNameDraft(tabOf('Login bug', 'why?'), []), 'Login bug')
  assert.equal(sideChatNameDraft(tabOf(null, 'why?'), []), 'why?')
  assert.equal(sideChatNameDraft(tabOf(null, null, { prompt: 'held one' }), []), 'held one')
  assert.equal(sideChatNameDraft(tabOf(null, null), []), '')
  // A long first message: the field starts with the clipped title, not the whole prompt,
  // and saving it untouched changes nothing.
  const long = 'word '.repeat(6000)
  const draft = sideChatNameDraft(tabOf(null, long), [])
  assert.ok(draft.length <= 200 && draft.endsWith('word…'), draft)
  assert.equal(sideChatRenameChanges(tabOf(null, long), draft, []), false)
})

test('the automatic title ignores the name: what a blank save leaves on the tab', () => {
  assert.equal(sideChatAutoTitle(tabOf('Login bug', 'why is it slow?'), []), 'why is it slow?')
  assert.equal(sideChatAutoTitle(tabOf('Login bug', null, { prompt: 'held one' }), []), 'held one')
  assert.equal(sideChatAutoTitle(tabOf('Login bug', null), []), null)
  const named = tabOf('Login bug', 'why is it slow?')
  const cleared = { ...named, side: { ...named.side, title: sideChatNameInput('   ') } }
  assert.equal(sideChatTabTitle(cleared, []), sideChatAutoTitle(named, []))
})

test('a save changes the tab only when it names it differently', () => {
  const unnamed = tabOf(null, 'why?')
  // The untouched automatic title is not frozen as a name; blank on an unnamed one is nothing.
  assert.equal(sideChatRenameChanges(unnamed, 'why?', []), false)
  assert.equal(sideChatRenameChanges(unnamed, '  why?  ', []), false)
  assert.equal(sideChatRenameChanges(unnamed, '', []), false)
  assert.equal(sideChatRenameChanges(unnamed, 'Login bug', []), true)
  const named = tabOf('Login bug', 'why?')
  assert.equal(sideChatRenameChanges(named, ' Login bug ', []), false)
  assert.equal(sideChatRenameChanges(named, '   ', []), true, 'clearing a name')
  assert.equal(sideChatRenameChanges(named, 'why?', []), true, 'the prompt\'s title as a name')
  // After a save the tab shows the name.
  assert.equal(sideChatTabTitle({ ...named, side: { ...named.side, title: sideChatNameInput(' Crypto ') } }, []), 'Crypto')
})

test('the title line: a button only with a side chat, an in-place field like SessionTitle', () => {
  const src = read('../../components/sessions/SideChatTitle.vue')
  assert.match(src, /const canRename = computed\(\(\) => !!props\.tab\.side\)/)
  assert.match(src, /<button\s+v-else-if="canRename"\s+ref="nameBtn"/)
  assert.match(src, /<span v-else class="min-w-0 flex-1 truncate text-xs font-semibold" :title="label">\{\{ label \}\}<\/span>/)
  assert.match(src, /@keydown\.esc="escUnlessIme\(\$event, cancel\)"/)
  assert.match(src, /returnFocusFrom\(null, nameBtn\.value, document, \{ lostToBody: true \}\)/)
  // The empty field shows what a blank save leaves: the automatic title, else "New side chat".
  assert.match(src, /const placeholder = computed\(\(\) => sideChatAutoTitle\(props\.tab, attachFileLabels\(\)\) \?\? t\('run\.sideChat\.untitled'\)\)/)
  assert.match(src, /:placeholder="placeholder"/)
  // Another tab or another main session drops the draft.
  assert.match(src, /watch\(\[currentRunId, \(\) => props\.tab\.key, \(\) => props\.tab\.side\?\.id\], reset\)/)
  // A failed save keeps the old name (the store sets it only on success) and says so.
  assert.match(src, /if \(!sideChatRenameChanges\(props\.tab, draft\.value, attachFileLabels\(\)\)\) return/)
  assert.match(src, /await store\.rename\(mainRunId, side\.id, draft\.value\)\s*\} catch \(e\) \{\s*toast\.error\(t\('run\.sideChat\.renameFailed'\), undefined, undefined, backendErrorText\(e, t\)\)/)
  assert.match(src, /defineExpose\(\{ start \}\)/)
})

test('the header: the title line component and Rename first in the ⋯ menu', () => {
  const tabs = read('../../components/sessions/SideChatTabs.vue')
  assert.match(tabs, /<SideChatTitle ref="titleEl" :tab="tab" :label="titleOf\(tab\)" \/>/)
  const menu = tabs.slice(tabs.indexOf('<DropdownMenu'), tabs.indexOf('</DropdownMenu>'))
  assert.match(menu, /<\/template>\s*<DropdownItem @click="onRename">\s*<Pencil class="h-3\.5 w-3\.5" \/>\{\{ t\('run\.rename'\) \}\}/)
  assert.ok(menu.indexOf('@click="onRename"') < menu.indexOf('@click="addToSession"'))
  assert.match(tabs, /function onRename\(\) \{\s*titleEl\.value\?\.start\(\)/)
})

test('the store renames through rename_run and sets the name on its tabs only after it succeeded', () => {
  const store = read('../../stores/sideChats.ts')
  assert.match(store, /await invoke<void>\('rename_run', \{ runId: sideRunId, title: name \}\)\s*const title = sideChatNameInput\(name\)\s*for \(const tab of byMain\.get\(mainRunId\)\?\.tabs \?\? \[\]\) if \(tab\.side\?\.id === sideRunId\) tab\.side\.title = title/)
  assert.match(store, /keep, rename, noteDetached/)
})

test('strings: the failed rename toast in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const run = JSON.parse(read(`../../i18n/locales/${lang}/run.json`))
    assert.equal(typeof run.sideChat.renameFailed, 'string', lang)
    assert.ok(run.sideChat.renameFailed.length > 0, lang)
  }
})
