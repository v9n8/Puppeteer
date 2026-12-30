// Unit tests for a side chat's title read from its first prompt (SE-59):
// lib/sideChatPromptTitle.ts, and its use by the tab title and the references.
// Run: node --test src/lib/__tests__/sideChatPromptTitle.test.mjs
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
const { sideChatTabHasTurn, sideChatTabTitle } = await import('../sideChat.ts')
const { SIDE_CHAT_PROMPT_MAX_CHARS, SIDE_CHAT_TITLE_MAX, sideChatKeptPrompt, sideChatPromptTitle } = await import('../sideChatPromptTitle.ts')
const { sideChatOutgoing } = await import('../sideChatComposer.ts')
const { withSideChats } = await import('../sideChatRefs.ts')
const { outgoingPrompt } = await import('../outgoingPrompt.ts')
const { fileQuote } = await import('../quote.ts')
const { sessionReferenceBlock, sideChatReferenceBlock } = await import('../sessionMentions.ts')
const { prReferenceBlock } = await import('../prMentions.ts')

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const EN_FILES = JSON.parse(read('../../i18n/locales/en/run.json')).attachFileLabel
const VI_FILES = JSON.parse(read('../../i18n/locales/vi/run.json')).attachFileLabel
// What i18n/attachFileLabels gives the desktop app: the label of every loaded language.
const LABELS = [EN_FILES, VI_FILES]

// The fields of a quote the prompt is written from (lib/quote `serializeQuotes`).
const quote = (excerpt, note) => ({ id: 'q', kind: 'text', excerpt, ...(note ? { note } : {}) })
// The prompt as the side chat composer builds it (lib/sideChatComposer → outgoingPrompt).
const sent = (text, quotes = [], filePaths = [], refs = [], label = EN_FILES) =>
  outgoingPrompt({ text, filePaths, quotes }, label, refs)
const tabOf = (prompt, held = null) => ({ side: { prompt }, held })
const title = (prompt) => sideChatPromptTitle(prompt, LABELS)
const tabTitle = (tab) => sideChatTabTitle(tab, LABELS)

const sideRefBlock = sideChatReferenceBlock([{ id: '1aae9a51-8e39-431b-b000-29116b8b1f28', short: '1aae9a51', title: 'Sync question', archived: false }])
const sessionRefBlock = sessionReferenceBlock([{ id: 'abc', short: 'abc', title: 'Old run', archived: false }])
const prRefBlock = prReferenceBlock([{
  account_id: 'acc-1', account_label: 'work', owner: 'o', repo: 'r', number: 1, title: 'PR 1',
  html_url: 'https://github.com/o/r/pull/1', updated_at: '2026-12-01T00:00:00Z',
}], { github_account_id: 'acc-1', github_account_ids: ['acc-1'] })

test('quote + note, nothing typed: the tab is titled by the note', () => {
  const prompt = sent('', [quote('Encrypted data is stored on both devices', 'Why do two devices need it?')])
  assert.equal(tabTitle(tabOf(prompt)), 'Why do two devices need it?')
})

test('quote only, no note: the first quote\'s excerpt, on one line, without `>`', () => {
  assert.equal(title(sent('', [quote('Encrypted data is stored on both devices')])), 'Encrypted data is stored on both devices')
  assert.equal(title(sent('', [quote('A'), quote('B')])), 'A')
  assert.equal(title(sent('', [quote('line one\nline two')])), 'line one line two')
  assert.equal(title(sent('', [quote('first\n\nsecond')])), 'first second')
  // A file quote's source line is not its excerpt.
  assert.equal(title(sent('', [fileQuote('q', 'export function serializeQuotes', { path: 'src/lib/quote.ts', lines: { start: 205, end: 216 } })])),
    'export function serializeQuotes')
  assert.equal(title(sent('', [fileQuote('q', 'x\ny', { path: 'src/a.ts', lines: { start: 3, end: 3 }, side: 'old' })])), 'x y')
  // A text quote starting with inline code keeps that line: only a source label is dropped.
  assert.equal(title(sent('', [quote('`npm run build`')])), '`npm run build`')
  assert.equal(title(sent('', [quote('`npm run build`\nthen test')])), '`npm run build` then test')
})

test('typed text, with or without quotes: notes first, then the typed part, never a `>`', () => {
  assert.equal(title(sent('And on mobile?', [quote('Encrypted data is stored', 'Why two devices?')])), 'Why two devices? And on mobile?')
  assert.equal(title(sent('Explain this', [quote('Encrypted data is stored')])), 'Explain this')
  assert.equal(title(sent('  Explain the\n\nsync   flow ')), 'Explain the sync flow')
  assert.equal(title(sent('', [quote('A', 'note A'), quote('B', 'note B')])), 'note A note B')
  assert.equal(title(sent('', [quote('A'), quote('B', 'note B')])), 'note B')
  assert.equal(title(sent('', [quote('first\n\nsecond', 'note')])), 'note')
  const file = fileQuote('q', 'let x = 1', { path: 'src/a.ts', lines: { start: 3, end: 3 }, side: 'old' }, 'why removed?')
  assert.equal(title(sent('', [file])), 'why removed?')
  for (const prompt of [
    sent('q', [quote('A', 'n')]), sent('', [quote('A')]), sent('', [file]), sent('typed', [quote('> nested')]),
  ]) assert.ok(!title(prompt).startsWith('>'), prompt)
  // Known limit: a note starting with `>` reads as a quote; the prompt has no mark telling them apart.
  assert.equal(title(sent('', [quote('A', '> b')])), 'A')
})

test('attached files and reference blocks are not part of the title', () => {
  assert.equal(title(sent('Fix this layout', [], ['/tmp/a.png', '/tmp/b.png'])), 'Fix this layout')
  assert.equal(title(sent('', [quote('Layout is broken here')], ['/tmp/a.png'])), 'Layout is broken here')
  assert.equal(title(sent('Compare with that chat', [], [], [sideRefBlock])), 'Compare with that chat')
  assert.equal(title(sent('see o/r#1', [], [], [prRefBlock])), 'see o/r#1')
  assert.equal(title(sent('', [quote('Q', 'my note')], ['/tmp/a.png'], [prRefBlock, sessionRefBlock, sideRefBlock])), 'my note')
  // Files only: nothing the user wrote, never the label or a path.
  assert.equal(title(sent('', [], ['/tmp/a.png'])), null)
})

test('the files block is read by the label of each language, not by its shape', () => {
  assert.notEqual(EN_FILES, VI_FILES)
  for (const label of LABELS) {
    assert.equal(title(sent('Fix this layout', [quote('Q')], ['/tmp/a.png'], [sideRefBlock], label)), 'Fix this layout')
    assert.equal(title(sent('', [quote('Q', 'my note')], ['C:\\r\\a.ts'], [], label)), 'my note')
    assert.equal(title(sent('', [], ['/tmp/a.png'], [], label)), null)
  }
  // A typed list of inline code looks like a files block, but its head is no files label.
  const typed = 'Run these:\n- `npm test`\n- `npm run build`'
  assert.equal(title(sent(typed)), 'Run these: - `npm test` - `npm run build`')
  assert.equal(title(sent(typed, [quote('Build fails')])), 'Run these: - `npm test` - `npm run build`')
  assert.equal(title(sent('Which is faster?\n\nOptions:\n- `pnpm i`')), 'Which is faster? Options: - `pnpm i`')
  assert.equal(title(sent(typed, [], ['/tmp/a.png'])), 'Run these: - `npm test` - `npm run build`')
})

test('nothing to show: null', () => {
  assert.equal(title(null), null)
  assert.equal(title(undefined), null)
  assert.equal(title(''), null)
  assert.equal(title('  \n\n '), null)
})

test('the tab title: its first prompt, else the held message, by the same rule', () => {
  assert.equal(tabTitle({ side: null, held: { prompt: sent('', [quote('Q', 'note')]) } }), 'note')
  assert.equal(tabTitle({ side: null, held: { prompt: sent('', [quote('Q')]) } }), 'Q')
  assert.equal(tabTitle({ side: null, held: { prompt: 'hi' } }), 'hi')
  assert.equal(tabTitle({ side: { prompt: 'P' }, held: { prompt: 'hi' } }), 'P')
  assert.equal(tabTitle({ side: { prompt: null }, held: null }), null)
  // An image-only prompt ('') has no words: "New side chat".
  assert.equal(tabTitle({ side: { prompt: '' }, held: null }), null)
})

test('a live tab and the same side chat after a restart read one title', () => {
  // Live: deliver stores the message's prompt; restored: side_chat_list returns the prompt as sent.
  const msg = sideChatOutgoing({ text: '', images: [], filePaths: ['/tmp/a.png'], quotes: [quote('Q', 'note')] }, EN_FILES, [], 'set-1')
  const restored = { id: 's1', prompt: msg.prompt }
  assert.equal(tabTitle(tabOf(msg.prompt)), 'note')
  assert.equal(tabTitle({ side: restored, held: null }), tabTitle(tabOf(msg.prompt)))
  assert.match(read('../../components/sessions/useSideChat.ts'), /if \(named\) s\.prompt = sideChatKeptPrompt\(msg\.prompt\)\n/)
})

// side_chat_list cuts the first prompt (src-tauri/src/runs/side_chat.rs `first_prompt`):
// trimmed, then its first 64 000 chars. The same cut, in Rust's terms: `str::trim`
// strips the Unicode White_Space code points, listed here one by one.
const RUST_WS = '\t\n\v\f\r \u0085\u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000'
const rustTrim = (s) => {
  const cps = Array.from(s)
  let a = 0
  let b = cps.length
  while (a < b && RUST_WS.includes(cps[a])) a++
  while (b > a && RUST_WS.includes(cps[b - 1])) b--
  return cps.slice(a, b).join('')
}
const CAP = 64000
const backendCut = (prompt) => Array.from(rustTrim(prompt)).slice(0, CAP).join('')

test('a live tab keeps its first prompt as side_chat_list returns it, so a long one reads one title', () => {
  assert.equal(SIDE_CHAT_PROMPT_MAX_CHARS, CAP)
  assert.match(read('../../../src-tauri/src/runs/side_chat.rs'), /const PROMPT_MAX_CHARS: usize = 64_000;/)
  assert.match(read('../../../src-tauri/src/runs/side_chat.rs'), /prompt_text\(&v\)\.trim\(\)\.chars\(\)\.take\(PROMPT_MAX_CHARS\)/)
  // A long quote and its note: the note is past the cut, so live and restored read the excerpt.
  const long = sent('', [quote('x'.repeat(CAP + 500), 'my note')])
  const kept = sideChatKeptPrompt(long)
  assert.equal(kept, backendCut(long))
  assert.equal(tabTitle(tabOf(kept)), tabTitle(tabOf(backendCut(long))))
  // The cut counts the `> ` too: CAP - 2 chars of the excerpt are left, and the title is a line of them.
  assert.equal(kept, `> ${'x'.repeat(CAP - 2)}`)
  assert.equal(tabTitle(tabOf(kept)), `${'x'.repeat(SIDE_CHAT_TITLE_MAX - 1)}…`)
  // Typed text near the cut with a file: the cut files block is no files block either way.
  const typed = sent('y'.repeat(CAP - 10), [], ['/tmp/a.png'])
  assert.equal(tabTitle(tabOf(sideChatKeptPrompt(typed))), tabTitle(tabOf(backendCut(typed))))
  // A held message reads as its send will keep it.
  assert.equal(tabTitle({ side: null, held: { prompt: long, images: [] } }), tabTitle(tabOf(kept)))
  // Code points, as Rust counts chars: an emoji is one char, two UTF-16 units.
  const emoji = '😀'.repeat(CAP + 1)
  assert.equal(Array.from(sideChatKeptPrompt(emoji)).length, CAP)
  assert.equal(sideChatKeptPrompt(emoji), backendCut(emoji))
  assert.equal(sideChatKeptPrompt('  short \n'), 'short')
  // Trimmed as Rust trims: U+FEFF is no White_Space (it stays), U+0085 is (it goes).
  const bom = '\uFEFF> quoted\n\nquestion'
  assert.equal(sideChatKeptPrompt(bom), bom)
  assert.equal(sideChatKeptPrompt(bom), backendCut(bom))
  assert.equal(tabTitle(tabOf(sideChatKeptPrompt(bom))), tabTitle(tabOf(backendCut(bom))))
  const nel = '\u0085 why? \u0085'
  assert.equal(sideChatKeptPrompt(nel), 'why?')
  assert.equal(sideChatKeptPrompt(nel), backendCut(nel))
  assert.equal(sideChatKeptPrompt(`\u0085${'z'.repeat(CAP + 5)}`), backendCut(`\u0085${'z'.repeat(CAP + 5)}`))
  assert.equal(sideChatKeptPrompt(' \u0085\n\u3000 '), '')
  assert.equal(sideChatKeptPrompt('\uFEFF'), '\uFEFF')
  // A long inner run of spaces is trimmed in linear time (a `\s+$` regex took seconds).
  const run = `a${' '.repeat(100000)}b`
  const t0 = performance.now()
  assert.equal(sideChatKeptPrompt(` ${run}\u0085`), `a${' '.repeat(CAP - 1)}`)
  assert.equal(sideChatKeptPrompt(`${' '.repeat(100000)}x`), 'x')
  assert.ok(performance.now() - t0 < 1000, 'sideChatKeptPrompt took too long')
  assert.equal(sideChatKeptPrompt(` ${run}\u0085`), backendCut(` ${run}\u0085`))
})

test('one maximum-size quote and its note: the note titles the tab, live and after a restart', () => {
  // 20 000 chars of excerpt (QUOTE_EXCERPT_MAX_CHARS), plain and in its longest
  // layout (one-char lines, each with its `> `), from a file and as text.
  const plain = 'w'.repeat(20000)
  const lines = 'a\n'.repeat(10000)
  const file = fileQuote('q', lines, { path: 'src/a.ts', lines: { start: 1, end: 10000 } }, 'my note')
  for (const prompt of [sent('', [quote(plain, 'my note')]), sent('', [quote(lines, 'my note')]), sent('', [file])]) {
    assert.ok(prompt.length > 20000 && prompt.length <= CAP, `${prompt.length} chars`)
    const live = sideChatKeptPrompt(prompt)
    assert.equal(live, backendCut(prompt))
    assert.equal(tabTitle(tabOf(live)), 'my note')
    assert.equal(tabTitle({ side: { prompt: backendCut(prompt) }, held: null }), 'my note')
  }
})

test('a long first message titles the tab with its first line\'s worth, cut with an ellipsis', () => {
  assert.equal(SIDE_CHAT_TITLE_MAX, 200)
  // A pasted log as the first message: live and restored read one short title.
  const typed = sent('log line '.repeat(3400))
  assert.ok(typed.length > 30000)
  const live = tabTitle(tabOf(sideChatKeptPrompt(typed)))
  assert.equal(live, tabTitle(tabOf(backendCut(typed))))
  assert.equal(live, `${'log line '.repeat(3400).slice(0, SIDE_CHAT_TITLE_MAX - 1)}…`)
  // A quote-only prompt: its excerpt is cut the same way.
  assert.equal(title(sent('', [quote('z'.repeat(30000))])), `${'z'.repeat(SIDE_CHAT_TITLE_MAX - 1)}…`)
  // Never half of a surrogate pair: the emoji the cut would split is left out.
  assert.equal(title('😀'.repeat(150)), `${'😀'.repeat(99)}…`)
  // At the limit: kept whole.
  assert.equal(title('a'.repeat(SIDE_CHAT_TITLE_MAX)), 'a'.repeat(SIDE_CHAT_TITLE_MAX))
})

test('a quote-only side chat is still referenced, under the same title', () => {
  const sides = [
    { id: 'side-1', from: 1, prompt: sent('', [quote('Q', 'my note')]), archived: false },
    { id: 'side-2', from: 1, prompt: sent('', [quote('Only the quote')]), archived: false },
  ]
  const { list, offered } = withSideChats([], sides, 'main', LABELS)
  assert.deepEqual(offered.map((m) => [m.id, m.title]), [['side-1', 'my note'], ['side-2', 'Only the quote']])
  assert.deepEqual(list.map((m) => m.title), ['my note', 'Only the quote'])
  assert.match(sideChatReferenceBlock(offered), /«my note»/)
})

test('a tab that sent a quote-only message keeps its turn when the panel hides', () => {
  const tab = { side: { prompt: sent('', [quote('Q')]) }, held: null, sending: false }
  assert.equal(sideChatTabHasTurn(tab, false), true)
})
