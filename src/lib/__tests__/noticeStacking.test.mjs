// CA-45: the update notice and the toasts share the bottom-right corner; the
// notice sits above the first toast so a toast does not cover its Install
// button. Also: a failed tool-record scan leaves a trace in the console.
// Static checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/noticeStacking.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

/** Tailwind `bottom-N` step of the first `fixed` element in a component. */
function bottomStep(src) {
  const cls = src.match(/class="(fixed [^"]*)"/)
  assert.ok(cls, 'no fixed element')
  const step = cls[1].match(/\bbottom-(\d+)\b/)
  assert.ok(step, 'no bottom-N class')
  return Number(step[1])
}

test('the update notice sits above the toast stack', () => {
  const notice = bottomStep(read('components/UpdateNotifier.vue'))
  const toasts = bottomStep(read('components/ui/ToastHost.vue'))
  assert.ok(notice > toasts, `UpdateNotifier bottom-${notice} must be above ToastHost bottom-${toasts}`)
})

test('a failed tool-record scan is logged with its run id', () => {
  const src = read('components/sessions/useRunLog.ts')
  const fn = src.match(/async function loadHistoryToolEntries\(runId: string\) \{([\s\S]*?)\n {2}\}/)
  assert.ok(fn, 'loadHistoryToolEntries not found')
  assert.match(fn[1], /catch \((\w+)\) \{\s*console\.warn\([^)]*\brunId\b[^)]*\1\)/)
})
