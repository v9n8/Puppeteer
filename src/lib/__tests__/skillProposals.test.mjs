// Unit tests for lib/skillProposals.ts (HE-30).
// Run: node --test src/lib/__tests__/skillProposals.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { proposalDiff, proposalFields, proposalFile, proposalSkill } from '../skillProposals.ts'

const p = (over) => ({
  id: 'x', action: 'update', skill_id: 's1', skill_name: 'review', name: null, description: null, target: null,
  path: null, content: null, run_id: 'r1', run_title: 'Nightly', created_at: 't', current: null, ...over,
})

test('the skill is named as it is now, else as proposed', () => {
  assert.equal(proposalSkill(p({})), 'review')
  assert.equal(proposalSkill(p({ action: 'create', skill_id: null, skill_name: null, name: 'fresh' })), 'fresh')
  assert.equal(proposalSkill(p({ skill_name: null })), 's1')
})

test('the file is SKILL.md unless a path is given', () => {
  assert.equal(proposalFile(p({})), 'SKILL.md')
  assert.equal(proposalFile(p({ action: 'write_file', path: 'references/a.md' })), 'references/a.md')
})

test('each action diffs the text it changes', () => {
  assert.deepEqual(proposalDiff(p({ action: 'create', content: 'new' })), { before: '', after: 'new' })
  assert.deepEqual(proposalDiff(p({ content: 'b', current: 'a' })), { before: 'a', after: 'b' })
  assert.equal(proposalDiff(p({ description: 'only this' })), null)
  assert.deepEqual(proposalDiff(p({ action: 'write_file', path: 'r.md', content: 'b', current: null })), { before: '', after: 'b' })
  assert.deepEqual(proposalDiff(p({ action: 'delete', current: 'all' })), { before: 'all', after: '' })
  assert.deepEqual(proposalDiff(p({ action: 'delete_file', path: 'r.md', current: 'gone' })), { before: 'gone', after: '' })
})

test('metadata changes are listed; an unchanged name is not', () => {
  assert.deepEqual(proposalFields(p({ name: 'review', description: 'Better', target: 'both' })), [['description', 'Better'], ['target', 'both']])
  assert.deepEqual(proposalFields(p({ name: 'renamed' })), [['name', 'renamed']])
  assert.deepEqual(proposalFields(p({ action: 'create', skill_name: null, name: 'fresh', description: 'New' })), [['description', 'New']])
})
