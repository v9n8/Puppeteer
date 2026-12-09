// Unit tests for lib/remoteNotes.ts (Remote Controller Note screens).
// Run: node --test src/lib/__tests__/remoteNotes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { noteDisplayTitle, noteListPreview, notePreview } from '../remoteNotes.ts'

test('noteDisplayTitle falls back to the first content line', () => {
  assert.equal(noteDisplayTitle({ title: ' Plan ', content: 'x' }), 'Plan')
  assert.equal(noteDisplayTitle({ title: '', content: '\n## Heading\nbody' }), 'Heading')
  assert.equal(noteDisplayTitle({ title: '', content: '' }), '')
})

test('notePreview flattens Markdown and truncates', () => {
  assert.equal(notePreview('# Title\n- **one**\n- [x] two\n\n> quote'), 'Title one two quote')
  const long = notePreview('a'.repeat(300), 10)
  assert.equal(long.length, 10)
  assert.ok(long.endsWith('…'))
})

test('noteListPreview skips the line used as the title', () => {
  assert.equal(noteListPreview({ title: '', content: '# Go-live\n- Backup\n- Alert' }), 'Backup Alert')
  assert.equal(noteListPreview({ title: 'T', content: 'body' }), 'body')
  assert.equal(noteListPreview({ title: '', content: '' }), '')
})

test('title and preview of an untitled note match the desktop list', () => {
  const note = { title: '', content: '```\n**Ship** `v2`\n```\n- [ ] _next_ step' }
  assert.equal(noteDisplayTitle(note), 'Ship v2')
  assert.equal(noteListPreview(note), 'next step')
  assert.equal(noteDisplayTitle({ title: '', content: '**Ship** `v2`' }), 'Ship v2')
})
