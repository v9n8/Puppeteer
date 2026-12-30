// Unit tests for lib/draftDiff.ts: whether two composer drafts show something
// different. A composer takes another window's draft only on a real difference,
// so the same content parsed again never moves the caret.
// Run: node --test src/lib/__tests__/draftDiff.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const { draftsDiffer } = await import('../draftDiff.ts')

const png = (data) => ({ media_type: 'image/png', data })
const fileQuote = (over = {}) => ({
  id: 'q1', kind: 'file', excerpt: 'let x = 1', path: '/src/a.ts', lines: { start: 3, end: 4 }, ...over,
})
const entryQuote = (over = {}) => ({
  id: 'q2', kind: 'entry', excerpt: 'reply', run_id: 'r1', source_entry_id: 'e1', block_index: 0, start: 0, end: 5, ...over,
})
const base = () => ({
  text: 'hello',
  images: [png('AAAA'), png('BBBB')],
  files: [{ name: 'a.ts', path: '/src/a.ts' }, { name: 'b.ts', path: '/src/b.ts' }],
  quotes: [fileQuote(), entryQuote()],
  sideChats: ['side-1', 'side-2'],
})

test('draftsDiffer: each field that differs is a difference', () => {
  const cases = {
    text: (d) => { d.text = 'hello!' },
    'file path': (d) => { d.files[1] = { name: 'b.ts', path: '/src/c/b.ts' } },
    'image media_type': (d) => { d.images[0] = { media_type: 'image/jpeg', data: 'AAAA' } },
    'image data': (d) => { d.images[0] = png('AAAB') },
    'one image fewer': (d) => { d.images.pop() },
    'images reordered': (d) => { d.images.reverse() },
    'one file more': (d) => { d.files.push({ name: 'c.ts', path: '/src/c.ts' }) },
    'files reordered': (d) => { d.files.reverse() },
    'quote excerpt': (d) => { d.quotes[0] = fileQuote({ excerpt: 'let x = 2' }) },
    'quote id': (d) => { d.quotes[0] = fileQuote({ id: 'q9' }) },
    'quote kind': (d) => { d.quotes[0] = { ...fileQuote(), kind: 'text' } },
    'quote lines': (d) => { d.quotes[0] = fileQuote({ lines: { start: 3, end: 5 } }) },
    'quote lines dropped': (d) => { const { lines, ...q } = fileQuote(); d.quotes[0] = q },
    'quote note added': (d) => { d.quotes[1] = entryQuote({ note: 'why?' }) },
    'quote offset': (d) => { d.quotes[1] = entryQuote({ end: 4 }) },
    'quote removed': (d) => { d.quotes.pop() },
    'quotes reordered': (d) => { d.quotes.reverse() },
    'quotes cleared': (d) => { delete d.quotes },
    'side chat added': (d) => { d.sideChats.push('side-3') },
    'side chats reordered': (d) => { d.sideChats.reverse() },
    'side chats cleared': (d) => { d.sideChats = [] },
  }
  for (const [name, change] of Object.entries(cases)) {
    const b = base()
    change(b)
    assert.equal(draftsDiffer(base(), b), true, name)
    assert.equal(draftsDiffer(b, base()), true, `${name} (other way round)`)
  }
})

test('draftsDiffer: same content is no difference, absent and empty lists alike', () => {
  // Fresh objects and strings each time, as a storage event parses them.
  assert.equal(draftsDiffer(base(), base()), false)
  const big = 'A'.repeat(100_000)
  assert.equal(
    draftsDiffer({ ...base(), images: [png(big)] }, { ...base(), images: [png(big.slice(0, -1) + 'A')] }),
    false,
    'equal image data in different strings',
  )
  const empty = { text: '', images: [], files: [] }
  assert.equal(draftsDiffer(empty, { text: '', images: [], files: [], quotes: [], sideChats: [] }), false)
  assert.equal(draftsDiffer({ ...empty, quotes: [], sideChats: [] }, empty), false)
  assert.equal(
    draftsDiffer({ ...empty, quotes: [entryQuote()] }, { ...empty, quotes: [entryQuote({ note: undefined })] }),
    false,
    'a note absent on one side and undefined on the other',
  )
  // Storage keeps no empty note (sanitizeDraftQuotes): the stored copy of a card is the same card.
  assert.equal(
    draftsDiffer({ ...empty, quotes: [entryQuote({ note: '' })] }, { ...empty, quotes: [entryQuote()] }),
    false,
    'an empty note',
  )
  // It keeps the side chat origin: the card's label and its jump depend on it.
  assert.equal(
    draftsDiffer({ ...empty, quotes: [entryQuote({ origin: 'side_chat' })] }, { ...empty, quotes: [entryQuote()] }),
    true,
    'the side chat origin',
  )
  // The file name is derived from the path: the path is what counts.
  assert.equal(
    draftsDiffer({ ...empty, files: [{ name: 'a.ts', path: '/src/a.ts' }] }, { ...empty, files: [{ name: '', path: '/src/a.ts' }] }),
    false,
  )
})
