// Unit tests for lib/prInboxStats.ts (size, CI dot, review decision, the
// reviewed-with-another-account split).
// Run: node --test src/lib/__tests__/prInboxStats.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  ciLabelKey,
  ciTone,
  decisionLabelKey,
  decisionTone,
  isReviewedElsewhere,
  prSize,
  splitReviewedElsewhere,
} from '../prInboxStats.ts'

test('prSize needs all three numbers; 0 is a known number', () => {
  assert.deepEqual(prSize({ additions: 120, deletions: 30, changed_files: 4 }), { add: 120, del: 30, count: 4 })
  assert.deepEqual(prSize({ additions: 0, deletions: 0, changed_files: 1 }), { add: 0, del: 0, count: 1 })
  assert.equal(prSize({ additions: null, deletions: 30, changed_files: 4 }), null)
  assert.equal(prSize({ additions: 120, deletions: null, changed_files: 4 }), null)
  assert.equal(prSize({ additions: 120, deletions: 30, changed_files: null }), null)
  // An item from an older backend has no such keys at all.
  assert.equal(prSize({}), null)
})

test('ciTone maps every GitHub rollup state; nothing else gets a dot', () => {
  assert.equal(ciTone('SUCCESS'), 'success')
  assert.equal(ciTone('FAILURE'), 'danger')
  assert.equal(ciTone('ERROR'), 'danger')
  assert.equal(ciTone('PENDING'), 'pending')
  assert.equal(ciTone('EXPECTED'), 'pending')
  for (const none of [null, undefined, '', 'NEUTRAL', 'success', 'toString']) assert.equal(ciTone(none), null)
})

test('ciLabelKey: ERROR reuses failure, EXPECTED reuses pending', () => {
  assert.equal(ciLabelKey('SUCCESS'), 'prInbox.ci.success')
  assert.equal(ciLabelKey('ERROR'), 'prInbox.ci.failure')
  assert.equal(ciLabelKey('FAILURE'), 'prInbox.ci.failure')
  assert.equal(ciLabelKey('EXPECTED'), 'prInbox.ci.pending')
  assert.equal(ciLabelKey(null), null)
})

test('decision label and tone; unknown or null shows nothing', () => {
  assert.equal(decisionLabelKey('APPROVED'), 'prInbox.decision.approved')
  assert.equal(decisionLabelKey('CHANGES_REQUESTED'), 'prInbox.decision.changesRequested')
  assert.equal(decisionLabelKey('REVIEW_REQUIRED'), 'prInbox.decision.reviewRequired')
  assert.equal(decisionTone('APPROVED'), 'success')
  assert.equal(decisionTone('CHANGES_REQUESTED'), 'error')
  assert.equal(decisionTone('REVIEW_REQUIRED'), 'neutral')
  for (const none of [null, undefined, '', 'DISMISSED', 'toString']) {
    assert.equal(decisionLabelKey(none), null)
    assert.equal(decisionTone(none), null)
  }
})

test('splitReviewedElsewhere hides flagged PRs unless shown', () => {
  const items = [
    { n: 1, reviewed_elsewhere_by: null },
    { n: 2, reviewed_elsewhere_by: 'Home' },
    { n: 3 },
    { n: 4, reviewed_elsewhere_by: 'Work' },
  ]
  const hidden = splitReviewedElsewhere(items, false)
  assert.deepEqual(hidden.visible.map(i => i.n), [1, 3])
  assert.equal(hidden.hiddenCount, 2)
  const shown = splitReviewedElsewhere(items, true)
  assert.deepEqual(shown.visible.map(i => i.n), [1, 2, 3, 4])
  assert.equal(shown.hiddenCount, 0)
  assert.deepEqual(splitReviewedElsewhere([], false), { visible: [], hiddenCount: 0 })
  assert.equal(isReviewedElsewhere({ reviewed_elsewhere_by: '' }), false)
})

test('a reviewed-elsewhere PR with new commits stays listed', () => {
  const items = [
    { n: 1, reviewed_elsewhere_by: 'Home', needs_rereview: true },
    { n: 2, reviewed_elsewhere_by: 'Home', needs_rereview: false },
  ]
  const { visible, hiddenCount } = splitReviewedElsewhere(items, false)
  assert.deepEqual(visible.map(i => i.n), [1])
  assert.equal(hiddenCount, 1)
})
