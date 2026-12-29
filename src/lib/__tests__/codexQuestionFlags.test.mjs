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
