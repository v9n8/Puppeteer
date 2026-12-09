// Unit tests for lib/notesPanel.ts (when Esc closes the Notes panel).
// Run: node --test src/lib/__tests__/notesPanel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { escClosesPanel, isTypingTarget } from '../notesPanel.ts'

const ESC = { key: 'Escape', ime: false, defaultPrevented: false, modalOpen: false, typing: false, panelOpen: true }

test('a plain Esc closes an open panel', () => {
  assert.equal(escClosesPanel(ESC), true)
})

test('Esc leaves the panel open while a field, a menu, a dialog or IME has it', () => {
  assert.equal(escClosesPanel({ ...ESC, typing: true }), false)
  assert.equal(escClosesPanel({ ...ESC, defaultPrevented: true }), false)
  assert.equal(escClosesPanel({ ...ESC, modalOpen: true }), false)
  assert.equal(escClosesPanel({ ...ESC, ime: true }), false)
})

test('nothing to close: a closed panel, or another key', () => {
  assert.equal(escClosesPanel({ ...ESC, panelOpen: false }), false)
  assert.equal(escClosesPanel({ ...ESC, key: 'Enter' }), false)
})

test('text fields and editable content are typing targets; buttons and nothing are not', () => {
  assert.equal(isTypingTarget({ tagName: 'INPUT' }), true)
  assert.equal(isTypingTarget({ tagName: 'TEXTAREA' }), true)
  assert.equal(isTypingTarget({ tagName: 'SELECT' }), true)
  // CodeMirror's content is contenteditable: every node inside reports it.
  assert.equal(isTypingTarget({ tagName: 'DIV', isContentEditable: true }), true)
  assert.equal(isTypingTarget({ tagName: 'BUTTON', isContentEditable: false }), false)
  assert.equal(isTypingTarget({ tagName: 'BODY' }), false)
  assert.equal(isTypingTarget(null), false)
})
