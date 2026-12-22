// Unit tests for lib/gitShip.ts (the commit dialog's rules: actions per
// remote, accounts, default-branch warning, draft guard).
// Run: node --test src/lib/__tests__/gitShip.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const {
  accountsFor,
  actionsFor,
  applyDraft,
  canCommit,
  canCreatePr,
  defaultAccount,
  editDraft,
  needsBranchWarning,
  newDraftField,
  showCommitEntry,
  startDraft,
  validBranchName,
} = await import('../gitShip.ts')

const remote = (over = {}) => ({
  name: 'origin',
  url: 'https://github.com/o/r.git',
  host: 'github.com',
  provider: 'github',
  transport: 'https',
  pr_supported: true,
  ...over,
})

const account = (id, over = {}) => ({ id, label: id, provider: 'github', host: 'github.com', is_default: false, has_token: true, ...over })

test('actionsFor: a PR only on GitHub, no push without HTTPS or SSH', () => {
  assert.deepEqual(actionsFor(remote()), ['commit', 'push', 'pr'])
  assert.deepEqual(actionsFor(remote({ provider: 'gitlab', host: 'gitlab.com', pr_supported: false })), ['commit', 'push'])
  assert.deepEqual(actionsFor(remote({ provider: 'other', pr_supported: false, transport: 'ssh' })), ['commit', 'push'])
  assert.deepEqual(actionsFor(remote({ transport: 'other', provider: 'other', pr_supported: false })), ['commit'])
  assert.deepEqual(actionsFor(null), ['commit'])
})

test('canCommit: a checked file and a message', () => {
  assert.equal(canCommit(new Set(['a']), 'fix: a'), true)
  assert.equal(canCommit(['a'], 'fix: a'), true)
  assert.equal(canCommit(new Set(), 'fix: a'), false)
  assert.equal(canCommit(['a'], '   \n'), false)
})

test('needsBranchWarning: only a push from the default branch', () => {
  assert.equal(needsBranchWarning({ is_default_branch: true }, 'push'), true)
  assert.equal(needsBranchWarning({ is_default_branch: true }, 'pr'), true)
  assert.equal(needsBranchWarning({ is_default_branch: true }, 'commit'), false)
  assert.equal(needsBranchWarning({ is_default_branch: false }, 'push'), false)
})

test('accounts: the remote provider and GitLab host decide; the project default comes first', () => {
  const accounts = [
    account('gh-a'),
    account('gh-b', { is_default: true }),
    account('gl-corp', { provider: 'gitlab', host: 'gitlab.corp.io', is_default: true }),
    account('gl-com', { provider: 'gitlab', host: 'gitlab.com' }),
  ]
  assert.deepEqual(accountsFor(accounts, remote()).map((a) => a.id), ['gh-a', 'gh-b'])
  assert.equal(defaultAccount(accounts, remote()), 'gh-b')
  const corp = remote({ provider: 'gitlab', host: 'gitlab.corp.io', pr_supported: false })
  assert.deepEqual(accountsFor(accounts, corp).map((a) => a.id), ['gl-corp'])
  assert.equal(defaultAccount(accounts, corp), 'gl-corp')
  // SSH pushes with the user's key; a GitHub PR still needs a GitHub account.
  const ssh = remote({ transport: 'ssh', url: 'git@github.com:o/r.git' })
  assert.deepEqual(accountsFor(accounts, ssh).map((a) => a.id), ['gh-a', 'gh-b'])
  assert.equal(defaultAccount(accounts, ssh), 'gh-b')
  const sshCorp = remote({ transport: 'ssh', provider: 'gitlab', host: 'gitlab.corp.io', pr_supported: false })
  assert.deepEqual(accountsFor(accounts, sshCorp), [])
  assert.equal(defaultAccount(accounts, sshCorp), null)
  // No default: one with a token.
  assert.equal(defaultAccount([account('x', { has_token: false }), account('y')], remote()), 'y')
})

test('canCreatePr: a chosen GitHub account with a token, over HTTPS or SSH', () => {
  const ssh = remote({ transport: 'ssh' })
  assert.equal(canCreatePr([account('gh-a')], ssh, 'gh-a'), true)
  assert.equal(canCreatePr([account('gh-a')], remote(), 'gh-a'), true)
  // No GitHub account: never sent with an empty id.
  assert.equal(canCreatePr([], ssh, ''), false)
  assert.equal(canCreatePr([account('gh-a')], ssh, ''), false)
  assert.equal(canCreatePr([account('gh-a', { has_token: false })], ssh, 'gh-a'), false)
  assert.equal(canCreatePr([account('gl', { provider: 'gitlab', host: 'github.com' })], ssh, 'gl'), false)
  assert.equal(canCreatePr([account('gh-a')], remote({ pr_supported: false }), 'gh-a'), false)
})

test('showCommitEntry: the uncommitted source of a git repository', () => {
  assert.equal(showCommitEntry('uncommitted', { top: '/r' }), true)
  assert.equal(showCommitEntry('uncommitted', null), false)
  assert.equal(showCommitEntry('session', { top: '/r' }), false)
  assert.equal(showCommitEntry('branch', { top: '/r' }), false)
})

test('validBranchName follows git rules', () => {
  for (const ok of ['feat/x', 'fix-1', 'release/2026.12', 'a@b']) assert.equal(validBranchName(ok), true, ok)
  for (const bad of ['', '-x', 'a..b', 'a b', 'x.lock', 'x/', '/x', 'x.', '@', 'a@{b', 'a~b', 'a^b', 'a:b', 'a?b', 'a*b', 'a[b', 'a\\b', 'a//b', '.x', 'a/.b', 'a\tb', 'a\u0001b']) {
    assert.equal(validBranchName(bad), false, JSON.stringify(bad))
  }
})

test('applyDraft: a draft fills the field only for the latest request and when nobody typed', () => {
  let f = newDraftField()
  const first = startDraft(f)
  f = first.field
  // The user types while the draft is on its way: the draft is dropped.
  f = editDraft(f, 'my own message')
  f = applyDraft(f, first.req, 'feat: drafted')
  assert.equal(f.text, 'my own message')
  // "Rewrite": a new request, its answer fills the field.
  const second = startDraft(f)
  f = second.field
  f = applyDraft(f, second.req, 'feat: drafted again')
  assert.equal(f.text, 'feat: drafted again')
  // A stale answer (an older request) never lands.
  const third = startDraft(f)
  f = applyDraft(third.field, second.req, 'stale')
  assert.equal(f.text, 'feat: drafted again')
})
