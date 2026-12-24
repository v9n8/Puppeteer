// UX-224: a #trigger InfoTip hands its tip to the wrapped control as aria-describedby. The
// wrapper span is never focused, so a description on it was never read, and the tooltip node
// exists only while open, so the description points at a hidden copy that is always there.
// Run: node --test src/lib/__tests__/infoTipTrigger.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')

const block = (src, start) => {
  const i = src.indexOf(start)
  assert.ok(i > 0, start)
  return src.slice(i, src.indexOf('</InfoTip>', i))
}

// The opening tag of the focusable control, so a binding on its icon or on InfoTip does not count.
const buttonTag = (b) => b.slice(b.indexOf('<button'), b.indexOf('>', b.indexOf('<button')))

test('InfoTip keeps a hidden copy of its text for as long as the trigger form is mounted', () => {
  const src = read('../../components/ui/InfoTip.vue')
  assert.match(src, /const descId = useId\(\)/)
  const template = src.slice(src.indexOf('<template>'))
  const trig = template.slice(template.indexOf('v-if="$slots.trigger"'), template.indexOf('<button'))
  assert.match(trig, /<slot name="trigger" :describedby="text \? descId : undefined" \/>/)
  // Hidden from sight and from browse-mode reading; aria-describedby still reads it.
  assert.match(trig, /<span v-if="text" :id="descId" class="sr-only" aria-hidden="true">\{\{ text \}\}<\/span>/)
  // Neither the copy nor the slot prop waits for the tip to show.
  assert.doesNotMatch(trig, /\bopen\b/)
  // The visible tooltip itself is unchanged.
  assert.match(template, /<div\s+v-if="open"\s+:id="id"/)
})

test('the permission prompt\'s two icons are described by their tips and keep their names', () => {
  const src = read('../../components/PermissionPrompt.vue')
  const names = { purposeTip: 'permission.agentSays', reasonTip: 'permission.whyAsk' }
  for (const [k, name] of Object.entries(names)) {
    const b = block(src, `<InfoTip v-if="${k}"`)
    assert.match(b, /<template #trigger="\{ describedby \}">/, k)
    assert.match(buttonTag(b), /:aria-describedby="describedby"/, k)
    assert.ok(buttonTag(b).includes(`:aria-label="t('${name}')"`), k)
  }
})

test('a locked engine tab is described by its tip and keeps its name', () => {
  const b = block(read('../../components/sessions/modelPicker/ModelPickerRail.vue'), '<InfoTip v-if="tab.disabled"')
  assert.match(b, /<template #trigger="\{ describedby \}">/)
  const tag = buttonTag(b)
  assert.match(tag, /:aria-describedby="describedby"/)
  assert.match(tag, /aria-disabled="true"/)
  assert.match(tag, /:aria-label="engineLabel\(tab\.engine\)"/)
})

test('triggers that already name or describe themselves are left alone', () => {
  for (const f of [
    '../../components/settings/AboutSettings.vue',
    '../../components/FeaturesSettings.vue',
    '../../components/FeatureOffHint.vue',
    '../../components/sessions/SideChatComposer.vue',
    '../../components/sessions/ComposerRefList.vue',
  ]) {
    assert.doesNotMatch(read(f), /#trigger="\{ describedby \}"/, f)
  }
  // Steer is the only composer trigger that binds the description.
  assert.equal(read('../../components/sessions/RunComposer.vue').match(/#trigger="\{ describedby \}"/g)?.length, 1)
  const hint = read('../../components/FeatureOffHint.vue')
  assert.match(hint, /:aria-describedby="descId"/)
  assert.match(hint, /<span :id="descId" hidden>/)
})
