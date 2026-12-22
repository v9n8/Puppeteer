// Unit tests for lib/treeKeys.ts (WAI-ARIA tree keyboard model of the file tree).
// Run: node --test src/lib/__tests__/treeKeys.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { rovingId, treeKeyAction, visibleRows } from '../treeKeys.ts'

// src/ (open) → a.ts, lib/ (closed, children loaded); empty/ (open, no children); README.md
const children = {
  '': [
    { path: 'src', is_dir: true },
    { path: 'empty', is_dir: true },
    { path: 'README.md', is_dir: false },
  ],
  src: [
    { path: 'src/a.ts', is_dir: false },
    { path: 'src/lib', is_dir: true },
  ],
  'src/lib': [{ path: 'src/lib/b.ts', is_dir: false }],
  empty: [],
}
const expanded = new Set(['', 'src', 'empty'])
const rows = visibleRows(children, expanded)

const key = (k, mods = {}) => ({ key: k, shiftKey: false, altKey: false, ctrlKey: false, metaKey: false, ...mods })
const act = (id, k, mods) => treeKeyAction(rows, id, key(k, mods))

test('visibleRows: lists only rows under expanded folders with level and parent', () => {
  assert.deepEqual(rows, [
    { id: 'src', level: 1, isDir: true, expanded: true, parentId: null },
    { id: 'src/a.ts', level: 2, isDir: false, expanded: false, parentId: 'src' },
    { id: 'src/lib', level: 2, isDir: true, expanded: false, parentId: 'src' },
    { id: 'empty', level: 1, isDir: true, expanded: true, parentId: null },
    { id: 'README.md', level: 1, isDir: false, expanded: false, parentId: null },
  ])
})

test('visibleRows: empty tree gives no rows', () => {
  assert.deepEqual(visibleRows({}, new Set()), [])
  assert.deepEqual(visibleRows({ '': [] }, new Set([''])), [])
})

test('rovingId: focused row wins, then active file, then first row', () => {
  assert.equal(rovingId(rows, 'src/lib', 'README.md'), 'src/lib')
  assert.equal(rovingId(rows, null, 'README.md'), 'README.md')
  assert.equal(rovingId(rows, null, null), 'src')
  assert.equal(rovingId(rows, null, undefined), 'src')
  assert.equal(rovingId([], null, null), null)
})

test('rovingId: hidden focused row falls back', () => {
  assert.equal(rovingId(rows, 'src/lib/b.ts', 'src/a.ts'), 'src/a.ts')
  assert.equal(rovingId(rows, 'gone.ts', 'src/lib/b.ts'), 'src')
})

test('treeKeyAction: ArrowDown and ArrowUp move one visible row and stop at the edges', () => {
  assert.deepEqual(act('src', 'ArrowDown'), { kind: 'focus', id: 'src/a.ts' })
  assert.deepEqual(act('src/lib', 'ArrowDown'), { kind: 'focus', id: 'empty' })
  assert.deepEqual(act('empty', 'ArrowUp'), { kind: 'focus', id: 'src/lib' })
  assert.equal(act('README.md', 'ArrowDown'), null)
  assert.equal(act('src', 'ArrowUp'), null)
})

test('treeKeyAction: Home and End jump to first and last row', () => {
  assert.deepEqual(act('src/lib', 'Home'), { kind: 'focus', id: 'src' })
  assert.deepEqual(act('src/a.ts', 'End'), { kind: 'focus', id: 'README.md' })
})

test('treeKeyAction: ArrowRight expands a closed folder', () => {
  assert.deepEqual(act('src/lib', 'ArrowRight'), { kind: 'expand', id: 'src/lib' })
})

test('treeKeyAction: ArrowRight on an open folder focuses its first child', () => {
  assert.deepEqual(act('src', 'ArrowRight'), { kind: 'focus', id: 'src/a.ts' })
})

test('treeKeyAction: ArrowRight on an empty open folder or a file does nothing', () => {
  assert.equal(act('empty', 'ArrowRight'), null)
  assert.equal(act('src/a.ts', 'ArrowRight'), null)
  assert.equal(act('README.md', 'ArrowRight'), null)
})

test('treeKeyAction: ArrowLeft collapses an open folder', () => {
  assert.deepEqual(act('src', 'ArrowLeft'), { kind: 'collapse', id: 'src' })
  assert.deepEqual(act('empty', 'ArrowLeft'), { kind: 'collapse', id: 'empty' })
})

test('treeKeyAction: ArrowLeft on a child focuses its parent', () => {
  assert.deepEqual(act('src/a.ts', 'ArrowLeft'), { kind: 'focus', id: 'src' })
  assert.deepEqual(act('src/lib', 'ArrowLeft'), { kind: 'focus', id: 'src' })
})

test('treeKeyAction: ArrowLeft on a closed root row does nothing', () => {
  assert.equal(act('README.md', 'ArrowLeft'), null)
})

test('treeKeyAction: Enter opens a file and toggles a folder', () => {
  assert.deepEqual(act('src/a.ts', 'Enter'), { kind: 'open', id: 'src/a.ts' })
  assert.deepEqual(act('src', 'Enter'), { kind: 'toggle', id: 'src' })
  assert.deepEqual(act('src/lib', 'Enter'), { kind: 'toggle', id: 'src/lib' })
})

test('treeKeyAction: Shift+F10 and ContextMenu key open the menu', () => {
  assert.deepEqual(act('src/a.ts', 'F10', { shiftKey: true }), { kind: 'menu', id: 'src/a.ts' })
  assert.deepEqual(act('src', 'ContextMenu'), { kind: 'menu', id: 'src' })
})

test('treeKeyAction: F10 without Shift and modified arrows are ignored', () => {
  assert.equal(act('src', 'F10'), null)
  // Cmd (macOS) and Ctrl / Alt (Windows, Linux) combos belong to app shortcuts.
  assert.equal(act('src', 'ArrowDown', { metaKey: true }), null)
  assert.equal(act('src', 'ArrowDown', { ctrlKey: true }), null)
  assert.equal(act('src', 'ArrowRight', { altKey: true }), null)
  assert.equal(act('src', 'Home', { ctrlKey: true }), null)
  assert.equal(act('src', 'End', { metaKey: true }), null)
  assert.equal(act('src', 'F10', { shiftKey: true, ctrlKey: true }), null)
  assert.equal(act('src', 'a'), null)
  assert.equal(act('src', 'Tab'), null)
})

test('treeKeyAction: single-row tree', () => {
  const one = visibleRows({ '': [{ path: 'only.md', is_dir: false }] }, new Set(['']))
  const k = (name) => treeKeyAction(one, 'only.md', key(name))
  assert.equal(k('ArrowDown'), null)
  assert.equal(k('ArrowUp'), null)
  assert.deepEqual(k('Home'), { kind: 'focus', id: 'only.md' })
  assert.deepEqual(k('End'), { kind: 'focus', id: 'only.md' })
  assert.deepEqual(k('Enter'), { kind: 'open', id: 'only.md' })
  assert.equal(treeKeyAction([], null, key('ArrowDown')), null)
})

test('treeKeyAction: unknown current row starts at first or last', () => {
  assert.deepEqual(act('gone.ts', 'ArrowDown'), { kind: 'focus', id: 'src' })
  assert.deepEqual(act(null, 'Home'), { kind: 'focus', id: 'src' })
  assert.deepEqual(act('gone.ts', 'ArrowUp'), { kind: 'focus', id: 'README.md' })
  assert.deepEqual(act(null, 'End'), { kind: 'focus', id: 'README.md' })
  assert.equal(act('gone.ts', 'Enter'), null)
  assert.equal(act('gone.ts', 'ArrowRight'), null)
})
