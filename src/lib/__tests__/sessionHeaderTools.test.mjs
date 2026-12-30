// Source checks for the Conversation's tools in the session header (SessionHeaderTools in
// RunHeader): their place, their header-style buttons, the narrow menu they fold into, and the
// shrink order that keeps the header one row.
// Run: node --test src/lib/__tests__/sessionHeaderTools.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))
const template = (src) => src.slice(src.indexOf('<template>'))

test('the header shows bookmarks, the tools, find, pop-out, then ⋯; its root is the size container', () => {
  const t = template(read('../../components/sessions/RunHeader.vue'))
  const at = (s) => t.indexOf(s)
  assert.ok(at('<SessionBookmarksMenu') >= 0 && at('<SessionBookmarksMenu') < at('<SessionHeaderTools'))
  assert.ok(at('<SessionHeaderTools') < at('run.findInSession'))
  assert.ok(at('run.findInSession') < at('run.dockToMain'))
  assert.ok(at('run.dockToMain') < at('<DropdownMenu v-if="menuBlocks.length"'))
  assert.match(t, /<div class="@container\/header /)
})

test('the tools use the header button style and keep their tooltips, states and conditions', () => {
  const src = read('../../components/sessions/SessionHeaderTools.vue')
  assert.doesNotMatch(src, /tool-btn|<style/)
  assert.match(src, /variant="ghost"\s+size="icon-sm"/)
  assert.match(src, /class="h-3\.5 w-3\.5"/)
  for (const need of [
    'formatAccelerator', 'ZEN_ACTION', ':aria-pressed="tool.pressed"', 'run.fork.fromTitle', 'run.fork.fromGoneTitle',
    'streamLog.activity.expandAll', 'streamLog.activity.collapseAll', 'run.toggleContentPanel', "'bg-primary/15 text-primary hover:text-primary'",
  ]) assert.ok(src.includes(need), need)
  // A disabled tool (fork in a pop-out, or its source gone) shows its tooltip through Button's own
  // title wrapper (it binds `disabled` and a title); no hand-made pointer-events override.
  assert.match(src, /:disabled="tool\.disabled"\s+:title="tool\.tip"/)
  assert.doesNotMatch(src, /pointer-events-auto/)
  // A pop-out stays on its one session: the fork link is disabled there.
  assert.match(src, /forkLinkable = computed\(\(\) => !!forkSourceRun\.value && !isSessionWindow\)/)
  assert.match(src, /if \(forkedFrom\.value\)/)
  assert.match(src, /if \(hasSteps\.value\)/)
  assert.match(src, /if \(hasSteps\.value && !uiLayout\.zen\)/)
  assert.match(src, /if \(canToggleContent\.value\)/)
})

test('below 28rem of header width the tools fold into one menu with the same rows', () => {
  const src = template(read('../../components/sessions/SessionHeaderTools.vue'))
  assert.match(src, /<div class="hidden items-center gap-1 @\[28rem\]\/header:flex">/)
  assert.match(src, /<div class="flex @\[28rem\]\/header:hidden">/)
  assert.match(src, /t\('run\.sessionTools'\)/)
  // Toggles are checkbox rows; both forms render the same `tools` list.
  assert.match(src, /'menuitem' : 'menuitemcheckbox'/)
  assert.match(src, /:aria-checked="tool\.pressed"/)
  assert.equal(src.split('v-for="tool in tools"').length, 3)
  assert.match(src, /<MentionedFiles :count="writtenCount" \/>/)
  assert.match(src, /<MentionedFiles :count="writtenCount" item \/>/)
  const files = read('../../components/MentionedFiles.vue')
  assert.match(files, /<DropdownItem v-if="item"/)
  assert.doesNotMatch(files, /isWriteTool|toolFileTargets/)
})

test('the name truncates first, then the flag chip; the buttons never shrink', () => {
  assert.match(read('../../components/sessions/SessionTitle.vue'), /<h1 v-else class="min-w-6 flex-1 /)
  const chip = read('../../components/sessions/SessionFlagChip.vue')
  assert.match(chip, /<DropdownMenu v-if="currentRun" align="left" class="min-w-9 \[&>span\]:min-w-0">/)
  assert.match(chip, /max-w-\[132px\] min-w-0 cursor-pointer overflow-hidden/)
  assert.match(read('../../components/sessions/RunHeader.vue'), /<div class="flex items-center gap-1 shrink-0">/)
})

test('"Session tools" is translated, and vi keeps "Session"', () => {
  assert.equal(json('../../i18n/locales/en/run.json').sessionTools, 'Session tools')
  const vi = json('../../i18n/locales/vi/run.json').sessionTools
  assert.match(vi, /Session/)
  assert.doesNotMatch(vi, /phiên/i)
})
