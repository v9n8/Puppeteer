// Secondary text must not be faded with `opacity-N`: on a text-muted-foreground
// or foreground parent it lands at the same contrast as text-…/N, below WCAG
// 4.5:1 (see textContrast.test.mjs). These tags hold plain text, not a
// disabled or loading state, so they use a colour token instead.
// Run: node --test src/lib/__tests__/textOpacity.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..')
const read = (path) => readFileSync(join(ROOT, path), 'utf8')

const OPACITY = /(?<![\w:/-])opacity-\d+/
// An opening tag, possibly over several lines; quoted attribute values may hold `>`.
const OPEN_TAG = /<[A-Za-z][\w.-]*(?:[^>"']|"[^"]*"|'[^']*')*>/y

/** Returns the whole opening tag that holds `marker` (an attribute) or renders it (text). */
function tagWith(source, marker) {
  const at = source.indexOf(marker)
  assert.ok(at >= 0, `no tag holds ${marker}`)
  OPEN_TAG.lastIndex = source.lastIndexOf('<', at)
  const tag = OPEN_TAG.exec(source)?.[0]
  assert.ok(tag, `no opening tag found for ${marker}`)
  // A reformat that moves the marker away from its tag must fail, not pass silently.
  assert.match(tag, /\bclass="/, `the tag found for ${marker} has no class attribute`)
  return tag
}

const PLAN_BAR = 'src/controller/components/SessionPlanUsageBar.vue'
const PLAN_BAR_TEXT = ['{{ r.label }}', '{{ r.reset }}', "t('controller.planBar.noPlanData')"]

// The raw error under a destructive Banner's title: the Banner sets text-foreground,
// so the detail line takes the muted token for its secondary weight.
const LOAD_ERROR_DETAIL = [
  'src/components/projects/ProjectFlags.vue',
  'src/components/projects/ProjectWorktreeScripts.vue',
  'src/components/settings/FlagsSettings.vue',
  'src/components/settings/ModelSettings.vue',
]

const SITES = [
  ['src/components/sessions/RunComposer.vue', ['v-if="msg.picksLabel"', 'v-if="msg.watchLabel"', 'v-if="msg.attachments"']],
  ['src/components/sessions/TurnStatusBar.vue', ['v-if="parts.detail"']],
  [PLAN_BAR, PLAN_BAR_TEXT],
  // The `+N` of a toned Badge keeps the Badge's tone colour at full strength.
  ['src/components/projects/ProjectOverview.vue', ['+{{ chip.extra }}']],
  ...LOAD_ERROR_DETAIL.map((file) => [file, ['{{ loadError }}']]),
]

for (const [file, markers] of SITES) {
  test(`${file}: secondary text carries no opacity class`, () => {
    const source = read(file)
    for (const marker of markers) {
      assert.doesNotMatch(tagWith(source, marker), OPACITY, `${marker} is faded with opacity`)
    }
  })
}

test('plan usage secondary text keeps a 4.5:1 token instead', () => {
  const source = read(PLAN_BAR)
  for (const marker of PLAN_BAR_TEXT) {
    assert.match(tagWith(source, marker), /\btext-muted-foreground\b/)
  }
})

test('loadError detail under a Banner title keeps a 4.5:1 token instead', () => {
  for (const file of LOAD_ERROR_DETAIL) {
    assert.match(tagWith(read(file), '{{ loadError }}'), /\btext-muted-foreground\b/, file)
  }
})
