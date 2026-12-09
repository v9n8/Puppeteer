// Unit tests for lib/noteLinks.ts (where a link in a note's rendered markdown points).
// Run: node --test src/lib/__tests__/noteLinks.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { noteLinkTarget, resolveNotePath } from '../noteLinks.ts'

test('web and mail links go to the OS', () => {
  assert.deepEqual(noteLinkTarget('https://a.example/x'), { kind: 'url', url: 'https://a.example/x' })
  assert.deepEqual(noteLinkTarget('HTTP://a.example'), { kind: 'url', url: 'HTTP://a.example' })
  assert.deepEqual(noteLinkTarget('mailto:a@b.example'), { kind: 'url', url: 'mailto:a@b.example' })
})

test('anything else is a file path: fragment dropped, escapes decoded', () => {
  assert.deepEqual(noteLinkTarget('docs/My%20file.md#top'), { kind: 'file', path: 'docs/My file.md' })
  assert.deepEqual(noteLinkTarget('/abs/path.ts'), { kind: 'file', path: '/abs/path.ts' })
  // A malformed escape keeps the raw text.
  assert.deepEqual(noteLinkTarget('a%E0%A4%A.md'), { kind: 'file', path: 'a%E0%A4%A.md' })
})

test('nothing to open: empty, or a fragment alone', () => {
  assert.equal(noteLinkTarget(''), null)
  assert.equal(noteLinkTarget('#section'), null)
})

test('a relative path resolves against the project root; an absolute one stays', () => {
  assert.equal(resolveNotePath('src/a.ts', '/p/root/'), '/p/root/src/a.ts')
  assert.equal(resolveNotePath('src/a.ts', '/p/root'), '/p/root/src/a.ts')
  assert.equal(resolveNotePath('/etc/x', '/p/root'), '/etc/x')
})
