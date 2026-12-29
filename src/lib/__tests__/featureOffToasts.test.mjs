// Commands a feature switch can refuse show the refusal toast (short text and a
// "Turn on in Features" button) through toastError; every other error keeps
// the text it showed before as the fallback, or a translated summary. Static
// check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/featureOffToasts.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const USE = 'const { toastError } = useFeatureErrorToast()'

// [before, after, keep]: `after` is the new call, its fallback the old toast
// argument (a raw error in it now translated, rawErrorText.test.mjs) or a
// translated summary; `before` (the old call) may stay only `keep` times, at
// the sites that are not command refusals.
const FILES = {
  'components/servers/ServerDetail.vue': [
    ['toast.error(String(e))', "toastError(e, { summary: t('errors.servers.saveFailed') })"],
  ],
  // The old text was the raw error alone: these now name what failed (rawErrorText.test.mjs).
  'components/projects/ProjectServers.vue': [
    ['toast.error(String(e))', "toastError(e, { summary: t('projectDetail.serversFailed') })"],
  ],
  'components/projects/ProjectAccounts.vue': [
    ['toast.error(String(e))', "toastError(e, { summary: t('projectDetail.accountFailed') })"],
  ],
  'components/sessions/useRunComposer.ts': [
    [
      "toast.error(t('sessionLink.pickerLinkFailed', { error: String(e) }))",
      "toastError(e, { fallback: t('sessionLink.pickerLinkFailed', { error: errorText(e, t) }) })",
    ],
    [
      "toast.error(t('run.sendFailed', { error: String(e) }))",
      "toastError(e, { fallback: t('run.sendFailed', { error: errorText(e, t) }) })",
    ],
  ],
  'components/sessions/useComposerEditResend.ts': [
    ['toast.error(rewindErrorMessage(e, t))', "else toastError(e, { summary: t('errors.session.rewindFailed') })"],
  ],
  'components/notes/RegularNoteCreate.vue': [
    [
      "toast.error(t('noteFields.saveFailed', { error: notes.error }))",
      "toastError(notes.failure, { fallback: t('noteFields.saveFailed', { error: notes.error }) })",
    ],
    [
      "toast.error(t('item.saveFailed', { error: String(e) }))",
      "toastError(e, { fallback: t('item.saveFailed', { error: backendErrorText(e, t) }) })",
    ],
  ],
  'components/QuickCaptureForm.vue': [
    [
      "toast.error(t('noteFields.saveFailed', { error: notes.error }))",
      "toastError(notes.failure, { fallback: t('noteFields.saveFailed', { error: notes.error }) })",
    ],
  ],
  'components/items/ItemListPane.vue': [
    [
      "toast.error(t('item.saveFailed', { error: notes.error }))",
      "toastError(notes.failure, { fallback: t('item.saveFailed', { error: notes.error }) })",
    ],
    [
      "toast.error(t('item.deleteFolderFailed', { error: notes.error }))",
      "toastError(notes.failure, { fallback: t('item.deleteFolderFailed', { error: notes.error }) })",
    ],
  ],
  'components/items/ItemBody.vue': [
    [
      "toast.error(t('item.saveFailed', { error: notes.error }))",
      "toastError(notes.failure, { fallback: t('item.saveFailed', { error: notes.error }) })",
    ],
  ],
  'composables/useNoteStatusChange.ts': [
    // A secret note keeps the plain toast (keep = 1): its errors are vault texts, never a refusal.
    ["toast.error(fallback)", 'else toastError(failure, { fallback })', 1],
  ],
  'components/items/RegularNoteDetail.vue': [
    ['toast.error(t(key, { error: notes.error }))', 'toastError(notes.failure, { fallback: t(key, { error: notes.error }) })'],
    [
      "toast.error(t('noteFields.saveFailed', { error: notes.error }))",
      "toastError(notes.failure, { fallback: t('noteFields.saveFailed', { error: notes.error }) })",
    ],
    [
      'toast.error(code ? t(`secretNotes.errors.${code}`) : String(e))',
      'toastError(e, { fallback: t(`secretNotes.errors.${code}`) })',
    ],
    [
      "toast.error(t('sessionLink.unlinkFailed', { error: errorCode(e).detail }))",
      "toastError(e, { fallback: t('sessionLink.unlinkFailed', { error: errorCode(e).detail }) })",
    ],
    [
      "toast.error(t('sessionLink.linkFailed', { error: errorCode(e).detail }))",
      "toastError(e, { fallback: t('sessionLink.linkFailed', { error: errorCode(e).detail }) })",
    ],
  ],
  'components/secretNotes/SecretNotesPane.vue': [
    // A vault refusal keeps its own message, any other error a translated summary (vaultToast).
    ['toast.error(errText(e))', "else toastError(e, { summary: t(summaryKey) })"],
    [
      "toast.error(t('noteFields.saveFailed', { error: errText(e) }))",
      "toastError(e, { fallback: t('noteFields.saveFailed', { error: errText(e) }) })",
    ],
  ],
  'components/secretNotes/VaultGate.vue': [
    ['toast.error(errText(e))', "else toastError(e, { summary: t('errors.secretNotes.setupFailed') })"],
  ],
  'components/secretNotes/VaultPasswordDialog.vue': [
    ['toast.error(errText(e))', "else toastError(e, { summary: t('errors.secretNotes.passwordFailed') })"],
  ],
  'components/slack/SlackMessageFiles.vue': [
    [
      "toast.error(t('slackThread.file.openFailed', { error: String(e) }))",
      "toastError(e, { fallback: t('slackThread.file.openFailed', { error: backendErrorText(e, t) }) })",
    ],
  ],
  'components/slack/SlackThreadPane.vue': [
    [
      "toast.error(t('slackThread.file.openFailed', { error: String(err) }))",
      "toastError(err, { fallback: t('slackThread.file.openFailed', { error: backendErrorText(err, t) }) })",
    ],
  ],
  'components/slack/SlackImageLightbox.vue': [
    [
      "toast.error(t('slackThread.file.openFailed', { error: String(e) }))",
      "toastError(e, { fallback: t('slackThread.file.openFailed', { error: backendErrorText(e, t) }) })",
    ],
  ],
  'components/slack/SlackThreadsPane.vue': [
    ['toast.error(String(e))', "toastError(e, { summary: t('errors.slack.trashFailed') })"],
  ],
}

// How many times the new line appears where one old line text covered several sites.
const COUNTS = {
  'components/secretNotes/SecretNotesPane.vue': { "vaultToast(e, 'errors.secretNotes.": 9 },
}

const read = (rel) => readFileSync(new URL(`../../${rel}`, import.meta.url), 'utf8')
const count = (src, s) => src.split(s).length - 1

for (const [rel, sites] of Object.entries(FILES)) {
  test(`${rel}: refusable command errors go through toastError with the old text as fallback`, () => {
    const src = read(rel)
    // In a .vue file the line sits alone at column 0 of <script setup>, not inside a handler.
    assert.ok(src.includes(rel.endsWith('.vue') ? `\n${USE}\n` : USE), 'useFeatureErrorToast() is called in setup')
    for (const [before, after, keep = 0] of sites) {
      assert.ok(src.includes(after), `missing: ${after}`)
      assert.equal(count(src, before), keep, `old call left: ${before}`)
    }
    for (const [line, n] of Object.entries(COUNTS[rel] ?? {})) assert.equal(count(src, line), n, line)
  })
}

test('useRunComposer calls useFeatureErrorToast synchronously, before its inner functions', () => {
  const src = read('components/sessions/useRunComposer.ts')
  const use = src.indexOf(USE)
  const firstInner = src.indexOf('\n  function ')
  assert.ok(use > 0 && use < firstInner)
})

test('inline errors read a refusal as the feature text', () => {
  assert.ok(read('views/ServersView.vue').includes('message: errorText(e, t)'))
  assert.ok(!read('views/ServersView.vue').includes('message: String(e)'))
  const gate = read('components/secretNotes/VaultGate.vue')
  assert.ok(gate.includes('unlockError.value = featureErrorMessage(e, t) ?? errText(e)'))
  assert.ok(!gate.includes('unlockError.value = errText(e)'))
})
