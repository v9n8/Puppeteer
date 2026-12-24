// UX-226: the default ⓘ button is described by a hidden copy of its text that exists for as long as
// the button is mounted. The tooltip renders only after focus has already moved, so pointing at it
// left the first focus without a description.
// Run: node --test src/lib/__tests__/infoTipDefault.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')

const src = read('../../components/ui/InfoTip.vue')
const template = src.slice(src.indexOf('<template>'))
// The button's own opening tag (none of its attribute values holds a '>'), and what it wraps.
const start = template.indexOf('<button')
const tagEnd = template.indexOf('>', start)
const openTag = template.slice(start, tagEnd)
const body = template.slice(tagEnd + 1, template.indexOf('</button>', tagEnd))

test('the default ⓘ button is described by a hidden copy of its text, not by the tooltip', () => {
  assert.ok(start > 0)
  assert.match(openTag, /\bv-else\b/)
  assert.match(openTag, /:aria-describedby="text \? descId : undefined"/)
  assert.equal(openTag.match(/aria-describedby/g)?.length, 1)
  // The description does not wait for the tip to show.
  assert.doesNotMatch(openTag, /\bopen\b/)
  // The copy sits inside the button, after the icon, hidden from sight and from browse mode.
  assert.match(
    body,
    /^\s*<Info class="h-3\.5 w-3\.5" \/>\s*(<!--[^\n]*-->\s*)?<span v-if="text" :id="descId" class="sr-only" aria-hidden="true">\{\{ text \}\}<\/span>\s*$/,
  )
  // One copy per form: the trigger form's and this one, in v-if / v-else branches.
  assert.equal(template.match(/:id="descId"/g)?.length, 2)
})

test('the default ⓘ button keeps its name, its handlers and the visible tooltip', () => {
  assert.ok(openTag.includes(`:aria-label="t('common.moreInfo')"`))
  for (const h of ['@click="onClick"', '@focus="show"', '@mouseenter="show"', '@mouseleave="onLeave"', '@blur="onLeave"']) {
    assert.ok(openTag.includes(h), h)
  }
  assert.match(src, /const id = useId\(\)/)
  assert.match(template, /<div\s+v-if="open"\s+:id="id"\s+ref="tip"\s+role="tooltip"/)
})
