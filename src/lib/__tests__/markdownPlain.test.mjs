// Unit tests for lib/markdownPlain.ts (a note line as plain text for titles and previews).
// Run: node --test src/lib/__tests__/markdownPlain.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { plainInline, plainLine, plainLines } from '../markdownPlain.ts'

test('plainInline: paired markers dropped, their text kept', () => {
  assert.equal(plainInline('**Ship** `v2`'), 'Ship v2')
  assert.equal(plainInline('*it* and _it_ and __bold__ and ***both***'), 'it and it and bold and both')
  assert.equal(plainInline('~~old~~ new'), 'old new')
  assert.equal(plainInline('see [the docs](https://x.y/z) and ![logo](a.png)'), 'see the docs and logo')
  assert.equal(plainInline('``a`b``'), 'a`b')
  assert.equal(plainInline('**bold, _nested_ inside**.'), 'bold, nested inside.')
  assert.equal(plainInline('*a* *b*,*c*'), 'a b,c')
})

test('plainInline: lone or in-word markers stay as typed', () => {
  assert.equal(plainInline('2*3=6'), '2*3=6')
  assert.equal(plainInline('2*3*4'), '2*3*4')
  assert.equal(plainInline('~/path/to'), '~/path/to')
  assert.equal(plainInline('__init__.py'), '__init__.py')
  assert.equal(plainInline('edit src/__init__.py now'), 'edit src/__init__.py now')
  assert.equal(plainInline('snake_case_name'), 'snake_case_name')
  assert.equal(plainInline('globs *.ts and *.vue'), 'globs *.ts and *.vue')
  assert.equal(plainInline('a ** b'), 'a ** b')
})

test('plainInline: code spans are not unwrapped further', () => {
  assert.equal(plainInline('run `**x**` now'), 'run **x** now')
  assert.equal(plainInline('`__init__`'), '__init__')
})

test('plainLine: block markers and inline ones, a fence line is empty', () => {
  assert.equal(plainLine('## **Ship** `v2`'), 'Ship v2')
  assert.equal(plainLine('- [x] done *now*'), 'done now')
  assert.equal(plainLine('  * bullet'), 'bullet')
  assert.equal(plainLine('3) third'), 'third')
  assert.equal(plainLine('1. Việc'), 'Việc')
  assert.equal(plainLine('999. last'), 'last')
  assert.equal(plainLine('2026. Kế hoạch'), '2026. Kế hoạch')
  assert.equal(plainLine('> quoted'), 'quoted')
  assert.equal(plainLine('```js'), '')
  assert.equal(plainLine('   '), '')
})

test('plainLines: empty and fence lines dropped', () => {
  assert.deepEqual(plainLines('\n```\ncode\n```\n# Title\n'), ['code', 'Title'])
  assert.deepEqual(plainLines(''), [])
})

test('plainInline: URLs and emails keep their underscores and stars', () => {
  assert.equal(plainInline('https://ex.com/a_b_c?x=_y_'), 'https://ex.com/a_b_c?x=_y_')
  assert.equal(plainInline('see http://x.com/__a__/b now'), 'see http://x.com/__a__/b now')
  assert.equal(plainInline('**see https://ex.com/a_b_**'), 'see https://ex.com/a_b_')
  assert.equal(plainInline('[https://ex.com/_a_](https://ex.com/_a_)'), 'https://ex.com/_a_')
  assert.equal(plainInline('(at https://ex.com/a_b_c)'), '(at https://ex.com/a_b_c)')
  assert.equal(plainInline('mail first_last_@ex_ample.com or a__b__c@x.io'), 'mail first_last_@ex_ample.com or a__b__c@x.io')

  // Trailing `_` / `~` / punctuation is not part of the URL, so a pair around it still closes.
  assert.equal(plainInline('_see https://x.com_'), 'see https://x.com')
  assert.equal(plainInline('__https://x.com/a__'), 'https://x.com/a')
  assert.equal(plainInline('~~https://x.com~~'), 'https://x.com')
  assert.equal(plainInline('_read https://x.com/a_b_ now'), 'read https://x.com/a_b now')
})

test('plainInline: link targets with parens or a title', () => {
  assert.equal(plainInline('[x](https://a.com/b_(c))'), 'x')
  assert.equal(plainInline('[x](u "t")'), 'x')
})

test('plainInline: a sentinel already in the text is left as typed', () => {
  assert.equal(plainInline('0 x'), '0 x')
  assert.equal(plainInline('`a` 7'), 'a 7')
})

test('plainLines: crafted long lines stay fast', () => {
  let nested = 'x'
  for (let i = 0; i < 4000; i++) nested = i % 2 ? ` *a ${nested} d* ` : ` _a ${nested} d_ `
  for (const line of ['!['.repeat(25000), '[a]('.repeat(12500), nested]) {
    const start = performance.now()
    plainLines(line)
    const ms = performance.now() - start
    // 1000 ms, not tighter: CI/load jitter; a catastrophic backtrack takes seconds
    assert.ok(ms < 1000, `${line.slice(0, 8)}… took ${ms.toFixed(1)} ms`)
  }
})

test('plainLines: many crafted lines stay fast', () => {
  for (const text of [('['.repeat(2000) + '\n').repeat(500), ('[a]('.repeat(500) + '\n').repeat(500)]) {
    const start = performance.now()
    plainLines(text)
    const ms = performance.now() - start
    // 1000 ms, not tighter: CI/load jitter; a catastrophic backtrack takes seconds
    assert.ok(ms < 1000, `${text.slice(0, 8)}… × 500 lines took ${ms.toFixed(1)} ms`)
  }
})
