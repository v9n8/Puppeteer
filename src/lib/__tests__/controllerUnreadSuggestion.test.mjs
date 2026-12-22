// Static checks of the phone app's parity with the desktop (FX-20): the
// suggested next prompt (UX-104) under the last turn, and the unread dot
// (UX-106) in the run browser. The repo has no component-mount tests, so the
// sources are read; the rules themselves are tested in promptSuggestion /
// runs::unread.
// Run: node --test src/lib/__tests__/controllerUnreadSuggestion.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const view = () => read('../../controller/components/SessionView.vue')

test('the session screen offers the suggestion with the desktop chip and rule', () => {
  const src = view()
  assert.match(src, /import PromptSuggestionChip from '@\/components\/sessions\/PromptSuggestionChip\.vue'/)
  assert.match(src, /shownSuggestion\(props\.entries\)/)
  assert.match(src, /<PromptSuggestionChip\s+v-if="suggestion && runId"\s+:run-id="runId"\s+:text="suggestion"\s+@use="composerEl\?\.useSuggestion\(\$event\)"/)
  // Under the log, inside the scroll area, so it reads as the end of the turn.
  assert.ok(src.indexOf('<PromptSuggestionChip') > src.indexOf('<StreamLog'))
  assert.ok(src.indexOf('<PromptSuggestionChip') < src.indexOf('</main>'))
  assert.match(src, /<SessionComposer\s+v-else\s+ref="composerEl"/)
})

test('a tap puts the suggestion in the draft to edit first, never sends it', () => {
  const src = read('../../controller/components/SessionComposer.vue')
  assert.match(src, /defineExpose\(\{ useSuggestion \}\)/)
  const fn = src.slice(src.indexOf('function useSuggestion('))
  const body = fn.slice(0, fn.indexOf('\n}\n'))
  assert.match(body, /text\.value = /)
  assert.doesNotMatch(body, /emit\('send'/)
})

test('the run browser shows the desktop unread mark', () => {
  assert.match(read('../../controller/protocol.ts'), /\n {2}unread\?: boolean\n/)
  const src = read('../../controller/components/RunBrowserView.vue')
  assert.match(src, /v-if="run\.unread"/)
})
