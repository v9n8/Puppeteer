// RT-12 (#25): the Steer button explains Steer vs Queue in an InfoTip that opens
// at once on hover (a native `title` shows late). InfoTip gets a `trigger` slot;
// without it, it stays the ⓘ button.
// Run: node --test src/lib/__tests__/steerTip.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))

test('InfoTip: a trigger slot wraps the given control, the default is still the ⓘ button', () => {
  const src = read('../../components/ui/InfoTip.vue')
  const template = src.slice(src.indexOf('<template>'))
  assert.match(template, /<slot name="trigger" :describedby="text \? descId : undefined" \/>/)
  // The wrapper opens on hover and keyboard focus inside it, and does not pin on click
  // (the click belongs to the wrapped control).
  const wrap = template.slice(template.indexOf('<span'), template.indexOf('<slot name="trigger"'))
  assert.match(wrap, /v-if="\$slots\.trigger"/)
  assert.match(wrap, /@mouseenter="show"/)
  assert.match(wrap, /@focusin="show"/)
  assert.doesNotMatch(wrap, /@click/)
  // The wrapper is never focused, so a description on it is never read.
  assert.doesNotMatch(wrap, /aria-describedby/)
  // The default ⓘ button keeps hover, focus and click-to-pin.
  const button = template.slice(template.indexOf('<button'), template.indexOf('</button>'))
  assert.match(button, /v-else/)
  assert.match(button, /@click="onClick"/)
  assert.match(button, /<Info class="h-3\.5 w-3\.5"/)
  assert.match(button, /:aria-describedby="text \? descId : undefined"/)
})

test('the Steer button sits in an InfoTip trigger, without a native title', () => {
  const src = read('../../components/sessions/RunComposer.vue')
  const i = src.search(/<InfoTip [^>]*:text="[^"]*t\('run\.steerTitle'\)[^"]*"/)
  assert.ok(i > 0, 'InfoTip with run.steerTitle')
  const block = src.slice(i, src.indexOf('</InfoTip>', i))
  assert.match(block, /<template #trigger="\{ describedby \}">/)
  const tag = block.slice(block.indexOf('<Button'), block.indexOf('>', block.indexOf('<Button')))
  assert.match(tag, /:aria-describedby="describedby"/)
  assert.match(block, /handleSendFollowUp\(true\)/)
  assert.doesNotMatch(block, /:title="t\('run\.steerTitle'\)"/)
})

// UX-179: Steer cannot change the running turn's model or effort, so it is held
// when the picks differ. It stays focusable (aria-disabled, not disabled) so its
// tip still opens on hover and keyboard focus.
test('a held Steer says why in its tip, stays focusable and does not steer on click', () => {
  const src = read('../../components/sessions/RunComposer.vue')
  const i = src.search(/<InfoTip [^>]*:text="[^"]*t\('run\.steerTitle'\)[^"]*"/)
  const block = src.slice(i, src.indexOf('</InfoTip>', i))
  assert.match(block, /:text="composerSteerHeld \? t\('run\.steerHeldTitle'\) : t\('run\.steerTitle'\)"/)
  assert.match(block, /:aria-disabled="composerSteerHeld \|\| undefined"/)
  // Held: no hover fill and no press squish from Button's outline variant.
  assert.match(block, /:class="composerSteerHeld \? 'opacity-50 cursor-default hover:bg-card active:scale-100' : undefined"/)
  assert.match(block, /@click="composerSteerHeld \|\| handleSendFollowUp\(true\)"/)
  assert.doesNotMatch(block, /\s:disabled=/)
})

test('the model list opens during a busy turn, with a hint, and stays locked once the turn is over', () => {
  const host = read('../../components/sessions/useComposerModelPicker.ts')
  assert.match(host, /modelsDisabled: currentStatus\.value === 'running' && !turnBusy\.value,/)
  assert.match(host, /nextMessageHint: turnBusy\.value,/)
  const list = read('../../components/sessions/modelPicker/ModelPickerList.vue')
  assert.match(list, /:disabled="disabled"/)
  const hint = list.indexOf('data-model-next-hint')
  assert.ok(hint > 0 && hint < list.indexOf('data-selection-hint'))
  assert.match(list, /<p v-if="nextMessageHint"[^>]*>\{\{ t\('run\.modelNextMessageHint'\) \}\}<\/p>/)
})

test('a queued chip shows its picks, and a held Send now says it waits for the turn end', () => {
  const src = read('../../components/sessions/RunComposer.vue')
  assert.match(src, /<span v-if="msg\.picksLabel"[^>]*truncate[^>]*>\{\{ msg\.picksLabel \}\}<\/span>/)
  const i = src.indexOf('@click="sendQueuedNow(msg.id)"')
  const button = src.slice(src.lastIndexOf('<button', i), i)
  // An InfoTip, not a native title: a title never opens on keyboard focus.
  const tip = src.slice(src.lastIndexOf('<InfoTip', i), i)
  assert.match(tip, /^<InfoTip :text="msg\.sendNowHeld \? t\('run\.queuedSendNowHeld'\) : t\('run\.queuedSendNow'\)">\s*<template #trigger>\s*<button/)
  assert.doesNotMatch(button, /:title=/)
  assert.match(button, /:aria-label="msg\.sendNowHeld \? t\('run\.queuedSendNowHeld'\) : t\('run\.queuedSendNow'\)"/)
  assert.match(button, /:aria-disabled="msg\.sendNowHeld \|\| undefined"/)
  assert.match(button, /:disabled="sendingFollowUp"/)
  // A held button gives no hover feedback, as if it would act.
  assert.match(button, /:class="\[\s*msg\.sendNowHeld \? 'opacity-40 cursor-default' : 'cursor-pointer hover:bg-foreground\/10',/)
  assert.doesNotMatch(button.match(/\sclass="[^"]*"/)[0], /hover:/)
})

// UX-210: only the window that sends the Queue edits a chip; a disabled button could not
// take focus, so aria-disabled keeps the tip reachable from the keyboard.
test('a chip\'s pencil in a window that does not send the Queue is aria-disabled, keeps its name and says where to edit', () => {
  const src = read('../../components/sessions/RunComposer.vue')
  const i = src.indexOf('@click="startQueuedEdit(msg.id)"')
  const tip = src.slice(src.lastIndexOf('<InfoTip', i), i)
  const button = src.slice(src.lastIndexOf('<button', i), i)
  assert.match(tip, /^<InfoTip :text="chipsEditable \? t\('run\.queuedEdit'\) : t\('run\.queuedEditOtherWindow'\)">\s*<template #trigger>\s*<button/)
  assert.match(button, /:aria-disabled="!chipsEditable \|\| undefined"/)
  assert.match(button, /:aria-label="t\('run\.queuedEdit'\)"/)
  assert.doesNotMatch(button, /\s:disabled=|:title=/)
  // The pencil keeps its own description, set only while it is read-only.
  assert.match(button, /:aria-describedby="chipsEditable \? undefined : editOtherWindowId"/)
  assert.match(src, /const editOtherWindowId = useId\(\)/)
  // One description, after the chip loop and still inside the queue block; only while read-only, and
  // hidden as loose text (aria-describedby still reads it).
  const block = src.slice(src.indexOf('<div v-if="queuedMessages.length"'), src.indexOf('<!-- Editing a sent message'))
  assert.match(block, /<\/div>\n\s*<\/div>\n(\s*<!--[^\n]*-->\n)?\s*<span v-if="!chipsEditable" :id="editOtherWindowId" class="sr-only" aria-hidden="true">\{\{ t\('run\.queuedEditOtherWindow'\) \}\}<\/span>\n\s*<\/div>\n\s*$/)
  const send = src.indexOf('@click="sendQueuedNow(msg.id)"')
  assert.doesNotMatch(src.slice(src.lastIndexOf('<InfoTip', send), src.indexOf('</InfoTip>', send)), /chipsEditable/)
  const remove = src.indexOf('@click="removeQueuedMessage(msg.id)"')
  assert.doesNotMatch(src.slice(src.lastIndexOf('<button', remove), remove), /chipsEditable/)
  assert.match(src.match(/const \{[^}]*\} = useRunSession\(\)/)[0], /\bchipsEditable\b/)
  assert.equal(read('../../components/sessions/useRunComposer.ts').match(/chipsEditable/g)?.length, 2)
})

test('the held-picks texts exist in en and vi, and vi keeps Model, Effort, Steer and Queue', () => {
  const keys = ['modelNextMessageHint', 'steerHeldTitle', 'steerHeldQueued', 'queuedSendNowHeld', 'queuedHeldPicks']
  const en = json('../../i18n/locales/en/run.json')
  const vi = json('../../i18n/locales/vi/run.json')
  for (const k of keys) {
    assert.ok(en[k], `en ${k}`)
    assert.ok(vi[k], `vi ${k}`)
    assert.match(vi[k], /\bModel\b/, `vi ${k}`)
    assert.match(vi[k], /\bEffort\b/, `vi ${k}`)
  }
  assert.match(vi.steerHeldTitle, /^Steer /)
  assert.match(vi.steerHeldTitle, /Queue \(Enter\): /)
  assert.match(en.steerHeldTitle, /Queue \(Enter\): /)
  // Held is not the sessions.steer setting being off: the wording must not read like it.
  assert.doesNotMatch(en.steerHeldTitle, /Steer is off/)
  assert.doesNotMatch(vi.steerHeldTitle, /Steer đang tắt/)
})

test('run.steerTitle says how Steer differs from Queue (en + vi)', () => {
  const en = json('../../i18n/locales/en/run.json').steerTitle
  const vi = json('../../i18n/locales/vi/run.json').steerTitle
  for (const s of [en, vi]) {
    assert.match(s, /^Steer: /)
    assert.match(s, /Queue \(Enter\): /)
  }
})
