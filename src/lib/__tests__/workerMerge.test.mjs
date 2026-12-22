// Unit tests for lib/workerMerge.ts (merge / diff of a conductor worker's
// branch from its result card, CA-47). Run: node --test src/lib/__tests__/workerMerge.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const {
  diffFileStat, diffTotals, diffWarning, mergeConfirmMessage, mergeOutcomeMessage, patchChunks, workerMergeState,
} = await import('../workerMerge.ts')

// A translator that shows the key, its params and the plural count, so the test reads the structure.
const t = (key, p, plural) =>
  `${key.replace('conductor.merge.', '')}${p ? JSON.stringify(p) : ''}${plural === undefined ? '' : `#${plural}`}`

const withWorktree = { worktree_path: '/tmp/wt/w1' }

test('workerMergeState: a finished worker with a worktree can be merged', () => {
  assert.deepEqual(workerMergeState(withWorktree, 'done', false), { disabled: false, reasonKey: null })
  assert.deepEqual(workerMergeState(withWorktree, 'failed', false), { disabled: false, reasonKey: null })
})

test('workerMergeState: off while running, without a worktree, or in the Trash, with the reason', () => {
  assert.deepEqual(workerMergeState(withWorktree, 'running', false), { disabled: true, reasonKey: 'conductor.merge.running' })
  assert.deepEqual(workerMergeState({ worktree_path: null }, 'done', false), { disabled: true, reasonKey: 'conductor.merge.noWorktree' })
  assert.deepEqual(workerMergeState({}, 'done', false), { disabled: true, reasonKey: 'conductor.merge.noWorktree' })
  // The run list has not loaded the worker: no worktree is known, so nothing to offer.
  assert.deepEqual(workerMergeState(undefined, 'done', false), { disabled: true, reasonKey: 'conductor.merge.noWorktree' })
  // The Trash wins: the other reasons do not matter for a trashed worker.
  assert.deepEqual(workerMergeState(withWorktree, 'running', true), { disabled: true, reasonKey: 'conductor.result.inTrash' })
})

test('mergeOutcomeMessage: a merge names the short commit, and the rescue when there was one', () => {
  const plain = mergeOutcomeMessage({ status: 'merged', commit: '0123456789abcdef', rescued: false }, t)
  assert.deepEqual(plain, { variant: 'success', text: 'merged{"commit":"0123456"}' })
  const rescued = mergeOutcomeMessage({ status: 'merged', commit: '0123456789abcdef', rescued: true }, t)
  assert.equal(rescued.variant, 'success')
  assert.equal(rescued.text, 'merged{"commit":"0123456"} rescued')
})

test('mergeOutcomeMessage: a conflict is an error listing the files, long lists cut with a count', () => {
  const two = mergeOutcomeMessage({ status: 'conflict', files: ['a.txt', 'src/b.rs'] }, t)
  assert.deepEqual(two, { variant: 'error', text: 'conflict{"files":"a.txt, src/b.rs"}' })
  const many = Array.from({ length: 12 }, (_, i) => `f${i}.txt`)
  const cut = mergeOutcomeMessage({ status: 'conflict', files: many }, t)
  assert.equal(cut.variant, 'error')
  // The count sits inside the JSON of the stub translator, so its quotes are escaped.
  assert.match(cut.text, /f0\.txt, .*f7\.txt, moreFiles\{\\"n\\":4\}/)
  assert.doesNotMatch(cut.text, /f8\.txt/)
})

test('diffWarning: only a truncated patch warns', () => {
  const d = { branch: 'b', base: 'c', files: [], patch: '', truncated: false }
  assert.equal(diffWarning(d, t), '')
  assert.equal(diffWarning({ ...d, truncated: true }, t), 'truncated')
})

test('diffFileStat and diffTotals: a binary file shows "-" and adds nothing to the totals', () => {
  assert.equal(diffFileStat({ path: 'a', added: 3, deleted: 1 }), '+3 −1')
  assert.equal(diffFileStat({ path: 'img.png', added: null, deleted: null }), '-')
  const d = {
    branch: 'b', base: 'c', patch: '', truncated: false,
    files: [{ path: 'a', added: 3, deleted: 1 }, { path: 'b', added: 0, deleted: 5 }, { path: 'img.png', added: null, deleted: null }],
  }
  assert.deepEqual(diffTotals(d), { files: 3, added: 3, deleted: 6 })
})

test('mergeConfirmMessage names the branch and what it brings, the file count as a plural', () => {
  const d = { branch: 'puppeteer/worker-w1', base: 'c', patch: '', truncated: false, files: [{ path: 'a', added: 2, deleted: 1 }] }
  const files = t('conductor.merge.fileCount', { n: 1 }, 1)
  assert.equal(files, 'fileCount{"n":1}#1')
  assert.equal(
    mergeConfirmMessage(d, t),
    `confirmMessage${JSON.stringify({ branch: 'puppeteer/worker-w1', files, added: 2, deleted: 1 })}`,
  )
})

test('the file count has a singular and a plural form in en, one form in vi', () => {
  const here = dirname(fileURLToPath(import.meta.url))
  const msgs = (lang) => JSON.parse(readFileSync(join(here, `../../i18n/locales/${lang}/conductor.json`), 'utf8')).merge
  assert.equal(msgs('en').fileCount, '{n} file | {n} files')
  assert.equal(msgs('vi').fileCount, '{n} file')
  for (const lang of ['en', 'vi']) assert.match(msgs(lang).confirmMessage, /\{files\}/)
})

test('a disabled Button with a reason keeps its tooltip on a wrapper: the Button itself takes no hover', () => {
  const here = dirname(fileURLToPath(import.meta.url))
  for (const file of ['WorkerResultCardsDesktop.vue', 'WorkerDiffDialog.vue']) {
    const src = readFileSync(join(here, `../../components/conductor/${file}`), 'utf8')
    const buttons = src.match(/<Button\b[^>]*>/g) ?? []
    assert.ok(buttons.length > 0, file)
    for (const b of buttons) {
      if (b.includes(':disabled=')) assert.doesNotMatch(b, /\s:?title=/, `${file}: ${b}`)
    }
  }
})

test('patchChunks: file headers, hunks, added / removed and context lines, consecutive lines grouped', () => {
  const patch = [
    'diff --git a/x.txt b/x.txt',
    'index 111..222 100644',
    '--- a/x.txt',
    '+++ b/x.txt',
    '@@ -1,3 +1,3 @@',
    ' keep',
    '-old',
    '--- a line that starts with dashes',
    '+new',
    '+++ a line that starts with pluses',
    ' tail',
    'diff --git a/n.txt b/n.txt',
    'new file mode 100644',
    '--- /dev/null',
    '+++ b/n.txt',
    '@@ -0,0 +1 @@',
    '+n',
  ].join('\n') + '\n'
  assert.deepEqual(patchChunks(patch), [
    { kind: 'meta', text: 'diff --git a/x.txt b/x.txt\nindex 111..222 100644\n--- a/x.txt\n+++ b/x.txt' },
    { kind: 'hunk', text: '@@ -1,3 +1,3 @@' },
    { kind: 'ctx', text: ' keep' },
    { kind: 'del', text: '-old\n--- a line that starts with dashes' },
    { kind: 'add', text: '+new\n+++ a line that starts with pluses' },
    { kind: 'ctx', text: ' tail' },
    { kind: 'meta', text: 'diff --git a/n.txt b/n.txt\nnew file mode 100644\n--- /dev/null\n+++ b/n.txt' },
    { kind: 'hunk', text: '@@ -0,0 +1 @@' },
    { kind: 'add', text: '+n' },
  ])
  assert.deepEqual(patchChunks(''), [])
})

test('the card and the dialog call the two worker commands kept for them, through the composable', () => {
  const here = dirname(fileURLToPath(import.meta.url))
  const read = (p) => readFileSync(join(here, p), 'utf8')
  const composable = read('../../components/conductor/useWorkerMerge.ts')
  assert.match(composable, /invoke<WorkerDiff>\('conductor_worker_diff', \{ workerId \}\)/)
  assert.match(composable, /invoke<MergeOutcome>\('conductor_worker_merge', \{ workerId \}\)/)
  // The Compare screen's pick merges through the same confirm, with its own command.
  assert.match(composable, /invoke<MergeOutcome>\(CMD_PICK_COMPARE, \{ runId: workerId \}\)/)
  // Merging always goes through the confirm dialog first.
  assert.match(composable, /if \(!\(await confirm\(\{[\s\S]*?\}\)\)\) return/)
  const card = read('../../components/conductor/WorkerResultCardsDesktop.vue')
  assert.match(card, /v-if="session"[\s\S]*t\('conductor\.merge\.viewDiff'\)[\s\S]*t\('conductor\.merge\.merge'\)/)
  assert.match(card, /<WorkerDiffDialog/)
})
