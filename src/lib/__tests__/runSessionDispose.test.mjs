// Results that land after their target moved on are dropped, not written:
// RunView unmounted while its mount still awaited (listeners would leak onto a
// dead view), the input of a run the user already left, and a stale turn's
// `run:done` clearing the live Bash output of the turn now running.
// Source checks: loading useRunSession needs the whole RunView. Whole-line,
// anchored patterns, so a commented-out or reordered line does not pass.
// Run: node --test src/lib/__tests__/runSessionDispose.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8')
const session = read('components/sessions/useRunSession.ts')
const mount = session.slice(session.indexOf('onMounted(async () => {'), session.indexOf('// When the window regains focus'))
const GUARD = '    if (disposed) return'

test('RunView unmounted mid-mount stops mounting and drops late listeners', () => {
  assert.match(session, /^  let disposed = false$/m)
  assert.match(session, /^  const keep = \(fn: UnlistenFn\): UnlistenFn \| null => \(disposed \? \(fn\(\), null\) : fn\)$/m)
  assert.match(session, /^  onUnmounted\(\(\) => \{\n    disposed = true$/m, 'onUnmounted sets the flag first')
  // Every unlisten the mount awaits goes through keep(), which calls it at once when disposed.
  const awaited = mount.match(/(?:keep\()?await (?:listen|getCurrentWebview\(\)\.onDragDropEvent)\b/g) ?? []
  assert.equal(awaited.length, 3)
  for (const a of awaited) assert.match(a, /^keep\(await /)
  // Each awaited listener but the last is followed by a check, so a dead view adds no more.
  const lines = mount.split('\n')
  const starts = lines.flatMap((l, i) => (l.includes('= keep(await ') ? [i] : []))
  for (const start of starts.slice(0, -1)) {
    const end = lines.findIndex((l, i) => i > start && /^ {4}\}?\)\)$/.test(l))
    assert.ok(end > start, `no end for the listener at mount line ${start}`)
    assert.equal(lines[end + 1], GUARD, `no disposed check after ${lines[start].trim()}`)
  }
  for (const call of ['await projectStore.fetchProjects()', 'await projectStore.listRepos(', 'await runsStore.fetchRuns(projectId.value, { keepOrder: false })']) {
    const after = mount.slice(mount.indexOf(call))
    assert.match(after, /^[^\n]*\n( {4}\}\n)? {4}if \(disposed\) return\n/, `no disposed check right after ${call}`)
  }
  // The route's search hit moves the global router: never from a dead view.
  assert.match(mount, /^ {6}if \(searchHit && !disposed\) await openRouteSearchHit\(searchHit\)$/m)
  assert.match(mount, /^ {4}if \(disposed\) return\n {4}window\.addEventListener\('focus', onAppFocus\)$/m)
})

test('the file-mention listener resolved after unmount is released at once', () => {
  const src = read('components/sessions/useRunComposer.ts')
  assert.match(src, /^  let unmounted = false$/m)
  assert.match(src, /^ {6}if \(unmounted\) unlisten\(\)\n {6}else mentionUnlisten = unlisten$/m)
  assert.match(src, /^  onUnmounted\(\(\) => \{\n    unmounted = true\n    mentionUnlisten\?\.\(\)$/m)
})

test('the run input is written only while that run is still the one asked for', () => {
  const src = read('components/sessions/useRunLog.ts')
  const start = src.indexOf('async function loadInputContent(')
  const body = src.slice(src.indexOf('await runsStore.readRunInput(runId)', start), src.indexOf('\n  }\n', start))
  assert.equal(body.match(/if \(inputContentRunId\.value === runId\)/g)?.length, 3)
})

test("a stale turn's run:done does not clear the live Bash output", () => {
  // Comments may name run:done; code must not listen to it here.
  const output = read('stores/runTaskOutput.ts').replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/.*$/gm, '')
  assert.doesNotMatch(output, /run:done/)
  assert.match(
    read('stores/liveRuns.ts'),
    /`run:done:\$\{runId\}`, \(event\) => \{\n {8}if \(isStaleDone\(activatedGenerations, runId, event\.payload\.generation\)\) return\n {8}useRunTaskOutputStore\(\)\.forget\(runId\)\n {8}flushEvents\(\)/,
    'forget runs in the run:done handler, after the stale check and before the flush',
  )
})
