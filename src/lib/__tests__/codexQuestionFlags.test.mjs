// Codex's request_user_input flags in the question modal: `isSecret` hides what
// is typed, `isOther: false` drops the free-text field. Claude's AskUserQuestion
// sends neither, so its questions keep the field as before.
// Run: node --test src/lib/__tests__/codexQuestionFlags.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const src = readFileSync(new URL('../../components/PermissionPrompt.vue', import.meta.url), 'utf8')
const script = src.slice(0, src.indexOf('</script>'))
const template = src.slice(src.indexOf('<template>'))

test('the flags are read with defaults that keep a Claude question unchanged', () => {
  assert.match(script, /isSecret: o\['isSecret'\] === true,/)
  assert.match(script, /isOther: o\['isOther'\] !== false,/)
})

test('the free-text field shows only when allowed, or when there is nothing else to answer with', () => {
  assert.match(script, /const showOther = computed\(\(\) => \{[^}]*q\.isOther \|\| q\.options\.length === 0/)
  const input = template.match(/<input[^>]*v-model="other\[step\]"[^>]*>/)?.[0] ?? ''
  assert.ok(input, 'free-text input')
  assert.match(input, /v-if="showOther"/)
  assert.match(input, /:type="currentQuestion\.isSecret \? 'password' : 'text'"/)
  assert.match(input, /:autocomplete="currentQuestion\.isSecret \? 'off' : undefined"/)
  assert.doesNotMatch(input, /\stype="text"/)
})

test('the keyboard skips the free-text stop when it is hidden', () => {
  assert.match(script, /function isOtherFocused\(\): boolean \{\s*return showOther\.value && /)
  assert.match(script, /function moveFocus\(delta: number\) \{\s*const len = otherIndex\.value \+ \(showOther\.value \? 1 : 0\)/)
})

// The phone's prompt (Controller) reads the same flags and names its field the same way.
const ctrl = readFileSync(new URL('../../controller/components/ControllerPermissionPrompt.vue', import.meta.url), 'utf8')
const ctrlScript = ctrl.slice(0, ctrl.indexOf('</script>'))
const ctrlTemplate = ctrl.slice(ctrl.indexOf('<template>'))
const locale = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/permission.json`, import.meta.url), 'utf8'))

// The opening tag (or span) of the first `<tag` that carries `marker`, up to its `>`.
const openTag = (text, tag, marker) =>
  [...text.matchAll(new RegExp(`<${tag}\\b[^>]*>`, 'g'))].map((m) => m[0]).find((s) => s.includes(marker)) ?? ''

test('the phone reads the flags and gates its free-text field like the desktop', () => {
  assert.match(ctrlScript, /isSecret: o\['isSecret'\] === true,/)
  assert.match(ctrlScript, /isOther: o\['isOther'\] !== false,/)
  assert.match(ctrlScript, /function showOther\(q: Question\): boolean \{\s*return q\.isOther \|\| q\.options\.length === 0/)
  const input = ctrlTemplate.match(/<input[^>]*v-model="other\[qi\]"[^>]*>/)?.[0] ?? ''
  assert.ok(input, 'free-text input')
  assert.match(input, /v-if="showOther\(q\)"/)
  assert.match(input, /:type="q\.isSecret \? 'password' : 'text'"/)
  assert.match(input, /:autocomplete="q\.isSecret \? 'off' : undefined"/)
  assert.doesNotMatch(input, /\stype="text"/)
})

test('an answer-only question has no "Other" label and no "Select one" hint, in both prompts', () => {
  assert.match(script, /const otherLabel = computed\(\(\) =>\s*t\(currentQuestion\.value\?\.options\.length \? 'permission\.otherPlaceholder' : 'permission\.answerPlaceholder'\)/)
  const input = openTag(template, 'input', 'v-model="other[step]"')
  assert.match(input, /:placeholder="otherLabel"/)
  assert.match(input, /:aria-label="otherLabel"/)
  const deskHint = template.match(/<span\b[^>]*>\s*\{\{ currentQuestion\.multiSelect/)?.[0] ?? ''
  assert.match(deskHint, /v-if="currentQuestion\.options\.length"/)

  assert.match(ctrlScript, /function otherLabel\(q: Question\): string \{\s*return t\(q\.options\.length \? 'permission\.otherPlaceholder' : 'permission\.answerPlaceholder'\)/)
  const cin = openTag(ctrlTemplate, 'input', 'v-model="other[qi]"')
  assert.match(cin, /:placeholder="otherLabel\(q\)"/)
  assert.match(cin, /:aria-label="otherLabel\(q\)"/)
  const hint = [...ctrlTemplate.matchAll(/<span\b[^>]*>\s*\{\{ q\.multiSelect/g)].map((m) => m[0])[0] ?? ''
  assert.match(hint, /v-if="q\.options\.length"/)
})

test('the answer label exists in both languages and the phone hint quotes the real button name', () => {
  for (const lang of ['en', 'vi']) {
    const p = locale(lang)
    assert.equal(typeof p.answerPlaceholder, 'string', lang)
    assert.ok(p.answerPlaceholder && p.answerPlaceholder !== p.otherPlaceholder, lang)
    const hint = p.controller.requestHint
    assert.ok(hint.includes(`"${p.always}"`), `${lang}: hint quotes "${p.always}"`)
  }
  assert.ok(!locale('en').controller.requestHint.includes('"Always"'))
  assert.ok(!locale('vi').controller.requestHint.includes('"Luôn"'))
})
