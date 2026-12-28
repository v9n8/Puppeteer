// Run: node --test src/lib/__tests__/projectTrustDetails.test.mjs
// The trust dialog groups what a project's Claude settings grant by file, then by key.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { toConfirmDetails } from '../projectTrustDetails.ts'

const labels = { broad: 'broad', more: (n) => `and ${n} more`, envNote: 'Names only' }
const item = (text, broad = false) => ({ text, broad })

test('groups by file in first-seen order, keeps key order and flags broad items', () => {
  const groups = toConfirmDetails(
    [
      { file: '.claude/settings.json', key: 'permissions.allow', items: [item('Bash(*)', true), item('Bash(npm test)')], more: 0 },
      { file: '.claude/settings.local.json', key: 'env', items: [item('API_TOKEN'), item('NODE_ENV')], more: 0 },
      { file: '.claude/settings.json', key: 'hooks', items: [item('Stop: echo [redacted]')], more: 3 },
    ],
    labels,
  )
  assert.deepEqual(groups, [
    {
      title: '.claude/settings.json',
      sections: [
        { label: 'permissions.allow', items: [{ text: 'Bash(*)', warn: 'broad' }, { text: 'Bash(npm test)' }] },
        { label: 'hooks', items: [{ text: 'Stop: echo [redacted]' }], more: 'and 3 more' },
      ],
    },
    {
      title: '.claude/settings.local.json',
      sections: [{ label: 'env', hint: 'Names only', items: [{ text: 'API_TOKEN' }, { text: 'NODE_ENV' }] }],
    },
  ])
})

test('the same key in two files gives two groups; a key with no item still names itself', () => {
  const groups = toConfirmDetails(
    [
      { file: 'a.json', key: 'env', items: [], more: 0 },
      { file: 'b.json', key: 'env', items: [item('X')], more: 0 },
    ],
    labels,
  )
  assert.deepEqual(groups.map((g) => g.title), ['a.json', 'b.json'])
  assert.deepEqual(groups[0].sections, [{ label: 'env', hint: 'Names only', items: [] }])
})

test('more appears only when items were cut', () => {
  const [group] = toConfirmDetails([{ file: 'f', key: 'permissions.allow', items: [item('Bash', true)], more: 0 }], labels)
  assert.equal('more' in group.sections[0], false)
  const [cut] = toConfirmDetails([{ file: 'f', key: 'permissions.allow', items: [item('Bash', true)], more: 480 }], labels)
  assert.equal(cut.sections[0].more, 'and 480 more')
})

test('an older payload without details gives no groups', () => {
  assert.deepEqual(toConfirmDetails(undefined, labels), [])
  assert.deepEqual(toConfirmDetails([], labels), [])
})
