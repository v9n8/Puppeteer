// Unit tests for lib/markdownMarks.ts (styling of markdown while it is typed).
// Run: node --test src/lib/__tests__/markdownMarks.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { markdownLanguage } from '@codemirror/lang-markdown'
import { collectMarks, markClassFor } from '../markdownMarks.ts'

const MUTED = 'cm-md-mark'

test('markers are muted', () => {
  for (const name of ['HeaderMark', 'EmphasisMark', 'CodeMark', 'QuoteMark', 'ListMark', 'TaskMarker', 'LinkMark']) {
    assert.equal(markClassFor(name), MUTED, name)
  }
})

test('headings, strong, emphasis and code get their own class; plain nodes none', () => {
  assert.equal(markClassFor('ATXHeading1'), 'cm-md-h1')
  assert.equal(markClassFor('ATXHeading2'), 'cm-md-h2')
  assert.equal(markClassFor('ATXHeading3'), 'cm-md-h3')
  assert.equal(markClassFor('ATXHeading6'), 'cm-md-h4')
  assert.equal(markClassFor('StrongEmphasis'), 'cm-md-strong')
  assert.equal(markClassFor('Emphasis'), 'cm-md-em')
  assert.equal(markClassFor('InlineCode'), 'cm-md-code')
  assert.equal(markClassFor('FencedCode'), 'cm-md-code')
  assert.equal(markClassFor('Paragraph'), null)
  assert.equal(markClassFor('Document'), null)
})

/** The marks of `text` as `cls:source` strings. */
function marksOf(text) {
  return collectMarks(markdownLanguage.parser.parse(text)).map((m) => `${m.cls}:${text.slice(m.from, m.to)}`)
}

test('collectMarks maps the parsed tree, outer node before its markers', () => {
  assert.deepEqual(marksOf('# Title'), ['cm-md-h1:# Title', `${MUTED}:#`])
  assert.deepEqual(marksOf('a **b** c'), ['cm-md-strong:**b**', `${MUTED}:**`, `${MUTED}:**`])
  assert.deepEqual(marksOf('x `y`'), ['cm-md-code:`y`', `${MUTED}:\``, `${MUTED}:\``])
  assert.deepEqual(marksOf('> q'), ['cm-md-quote:> q', `${MUTED}:>`])
  assert.deepEqual(marksOf('- [x] done'), [`${MUTED}:-`, `${MUTED}:[x]`])
})

test('plain text has no marks', () => {
  assert.deepEqual(marksOf('just words'), [])
})
