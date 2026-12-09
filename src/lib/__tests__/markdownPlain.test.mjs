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
  assert.equal(plainLine('> quoted'), 'quoted')
  assert.equal(plainLine('```js'), '')
  assert.equal(plainLine('   '), '')
})

test('plainLines: empty and fence lines dropped', () => {
  assert.deepEqual(plainLines('\n```\ncode\n```\n# Title\n'), ['code', 'Title'])
  assert.deepEqual(plainLines(''), [])
})
