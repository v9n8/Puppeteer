// Error toasts and inline banners show the error in the UI language: a toast gets a
// translated "what failed" line with the error as its detail (toastError with
// `summary`, or toast.error(summary, …, backendErrorText(e, t)) outside setup), and a
// banner shows backendErrorText(e, t); a translated message's `{error}` is
// backendErrorText(e, t) too. The raw error text alone is what this scan rejects.
// Static, like settingsErrorToasts.test.mjs: the repo has no mount tests.
// Every .ts and .vue file of src/ is scanned (tests and comment lines aside); a line
// kept on purpose goes in KEPT with its reason.
// Run: node --test src/lib/__tests__/rawErrorText.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'

const RAW_ERROR_PATTERNS = [
  // A toast whose only line is the raw error.
  /toast\.error\(String\(/,
  // toastError's fallback replaces the translated summary with the raw error.
  /fallback:\s*String\((?:e|err|error)\)/,
  // A banner set to the raw error; `String(e) === 'busy'` is a comparison, not display.
  /(?:\.value|\]|\.error)\s*=\s*String\((?:e|err|error)\)(?!\s*===)/,
  // A per-row banner map entry set to the raw error (`{ ...errors, [key]: String(e) }`).
  /\[\w+\]:\s*String\((?:e|err|error)\)/,
  // A ternary whose other arm is the raw error alone (`code ? t(…) : String(e)`);
  // the `)` before the `:` keeps `t('…', { error: String(e) })` out (the `t(…, { error: … })` entry below takes it).
  /\?[^:?]*\)\s*:\s*String\((?:e|err|error)\)/,
  // A state object whose `error` field a template shows; `t('…', { error: String(e) })`
  // closes its params with `})`, which the lookahead leaves out (the `t(…, { error: … })` entry below takes it).
  /\berror:\s*String\((?:e|err|error)\)\s*\}(?!\s*\))/,
  // A notice or result object whose `text` / `message` field a template shows.
  /\b(?:text|message):\s*String\((?:e|err|error)\)/,
  // A toast whose only line is the error, translated only when it has a code.
  /toast\.error\((?:backendErrorText|errorText|errText)\(/,
  // toastError's fallback is the toast's only line: a helper that gives back the raw
  // error when it has no code must not fill it (use `summary`, the error goes below).
  /fallback:\s*(?:backendErrorText|errorText|errText|rewindErrorMessage)\((?:e|err|error)\b/,
  // A settled promise's raw rejection, kept for a message (`String(r.reason)`); a check
  // such as `String(r.reason).includes(…)` goes on with `.` and is left out.
  /String\(\w+\.reason\)(?!\.)/,
  // A state entry patched with the raw error (`Object.assign(entry, { error: String(e) })`).
  /Object\.assign\(.*\berror:\s*String\((?:e|err|error)\)/,
  // A result message set to the raw error; `const message = String(e)` only declares it.
  /(?<!(?:const|let|var)\s+)\bmessage\s*=\s*String\((?:e|err|error)\)/,
  // A failed outcome's raw error as a toast's only line.
  /toast\.error\(\w+\.error\)/,
  // A multi-line ternary's other arm on its own line (`  : String(e)`).
  /^\s*:\s*String\((?:e|err|error)\)/,
  // A Map entry whose `error` a template shows (`logs.set(id, { error: String(e) })`).
  /\.set\([^,]+,\s*\{\s*error:\s*String\((?:e|err|error)\)/,
  // A translated message whose `{error}` param is the raw error: pass backendErrorText(e, t),
  // which translates a coded error and gives the rest back as it came.
  /\bt\([^,]+,\s*\{[^}]*\berror:\s*String\((?:e|err|error)\)/,
  // A hard-coded English line around the error (`Error: ${…}`, `⚠ Couldn't … ${…}`).
  /`(?:⚠ )?(?:Error:|Couldn't) [^`]*\$\{/,
]

// Raw text kept on purpose: never shown as is.
const KEPT = new Set([
  // Translated when read, by localizedError (a store with a translating getter follows it).
  'stores/modelCatalog.ts: thrown.value = String(e)',
  // Only compared with 'unsupported' (lib/windowThumbs.ts shouldShowBanner), never shown.
  'stores/openWindows.ts: res = { label, error: String(e) }',
  // Opening a file or a window fails inside Tauri: no backend code, nothing to translate.
  "composables/useNoteLinks.ts: toast.error(t('item.openFileFailed', { path: abs, error: String(err) }))",
  "components/app/DetachButton.vue: if (!isWindowErrorReported(e)) toast.error(t('nav.windowOpenFailed', { error: String(e) }))",
  "lib/windowCreateGuard.ts: useToast().toast.error(i18n.global.t('nav.windowOpenFailed', { error: String(e) }))",
  "lib/sessionWindow.ts: useToast().toast.error(i18n.global.t('nav.windowOpenFailed', { error: String(e) }))",
  // Remote is locked off for this release; its toast says nothing a user can reach.
  "components/RemoteIndicator.vue: toast.error(t('misc.remoteIndicator.disconnectFailed', { error: String(e) }))",
])
const skipped = (path, line) => KEPT.has(`${path}: ${line.trim()}`)

const src = (path) => new URL(`../../${path}`, import.meta.url)
const read = (path) => readFileSync(src(path), 'utf8')
const files = (scope) => scope && !scope.endsWith('/') ? [scope]
  : readdirSync(src(scope), { recursive: true }).filter((f) => /\.(ts|vue)$/.test(f)).sort().map((f) => scope + f.replaceAll('\\', '/'))
const isComment = (line) => /^\s*(?:\/\/|\*|\/\*)/.test(line)

test('no file in src shows a raw error as a toast or banner', () => {
  const hits = []
  for (const path of files('').filter((f) => !f.startsWith('lib/__tests__/'))) {
    read(path).split('\n').forEach((line, i) => {
      if (isComment(line) || skipped(path, line)) return
      if (RAW_ERROR_PATTERNS.some((re) => re.test(line))) hits.push(`${path}:${i + 1}: ${line.trim()}`)
    })
  }
  assert.deepEqual(hits, [])
})

// A failed copy to the clipboard (or link open) says why: the error is the toast's detail line.
const DETAIL_TOASTS = [
  'components/InboxApiSettings.vue',
  'components/items/RegularNoteDetail.vue',
  'components/remote/RemoteSessionModal.vue',
  'components/sessions/LocalCommandMark.vue',
  'components/settings/AccountLoginProgress.vue',
  'components/settings/GoogleOauthPanel.vue',
  'components/slack/SlackMessage.vue',
  'components/slack/SlackThreadsPane.vue',
  'lib/fileActions.ts',
]

test('a failed copy or open toast keeps the error as its detail', () => {
  const hits = []
  for (const path of DETAIL_TOASTS) {
    const toasts = read(path).split('\n').filter((line) => /toast\.error\(t\([^\n]*(?:[cC]opy\w*Failed|FailedCopy|openFailed)/.test(line))
    if (!toasts.length) hits.push(`${path}: no copy / open toast found`)
    for (const line of toasts) if (!line.includes(', undefined, undefined, backendErrorText(e, t))')) hits.push(`${path}: ${line.trim()}`)
  }
  assert.deepEqual(hits, [])
})

test('the Slack DM scope check shows the translated error inside its sentence', () => {
  const src = read('components/settings/channels/SlackChannelEditor.vue')
  assert.match(src, /t\('mcp\.slackDm\.checkFailed', \{ error: backendErrorText\(e, t\) \}\)/)
  assert.doesNotMatch(src, /error: (?:String\(e\)|e\.message)/)
})

test('a failed impact apply toasts a translated line with the error as detail', () => {
  const src = read('composables/useImpactConfirm.ts')
  assert.match(src, /toast\.error\(t\('errors\.impact\.failed'\), undefined, undefined, backendErrorText\(error, t\)\)/)
  assert.doesNotMatch(src, /toast\.error\(error\)/)
})

test('the patterns catch the raw shapes and leave an error inside a translated message alone', () => {
  const raw = (line) => RAW_ERROR_PATTERNS.some((re) => re.test(line))
  for (const line of [
    'toast.error(String(e))',
    'openUrl(url).catch((err) => toast.error(String(err)))',
    'toastError(e, { fallback: String(e) })',
    'toastError(e, { fallback: code ? t(`secretNotes.errors.${code}`) : String(e) })',
    "toast.error(String(e).includes('project_is_home') ? t('projects.errorHomeFolder') : String(e))",
    'loadError.value = String(e)',
    'saveError[phase] = String(e)',
    'diskSide.value = { label, path: props.item.path, content: null, error: String(e) }',
    "next = { state: 'error', error: String(e) }",
    'notice.value = { text: String(err), tail: false }',
    'testResult.value = { ok: false, message: String(e) }',
    'toast.error(backendErrorText(e, t))',
    'toast.error(errorText(e, t))',
    'else errors.push(String(r.reason))',
    'run.error = String(e)',
    'errors.value = { ...errors.value, [key]: String(e) }',
    "Object.assign(live(), { phase: 'error', error: String(e) })",
    'message = String(e)',
    'toast.error(outcome.error)',
    'toastError(e, { fallback: errText(e) })',
    'toastError(e, { fallback: backendErrorText(e, t) })',
    'toastError(e, { fallback: rewindErrorMessage(e, t) })',
    'toast.error(errText(e))',
    '      : String(e)',
    'logs.set(r.id, { error: String(e) })',
    'live.appendOutput(id, `Error: ${errorText(e, t)}`)',
    "const line = `⚠ Couldn't send the permission answer for ${req.tool_name}: ${String(e)}.`",
    "toast.error(t('prInbox.bulk.itemFailed', { repo, number, error: String(e) }))",
    "toastError(e, { fallback: t('run.sendFailed', { error: String(e) }) })",
    "actionMsg.value = t('stats.action.backfillFailed', { error: String(e) })",
    "checkError.value = t('mcp.slackDm.checkFailed', { error: String(e) })",
  ]) assert.ok(raw(line), line)
  for (const line of [
    "toastError(e, { summary: t('library.saveFailed') })",
    "error.value = String(e) === 'busy' ? t('storageCleanup.busy') : t('storageCleanup.failed')",
    'const message = String(e)',
    "toastError(e, { fallback: t(`secretNotes.errors.${code}`) })",
    'toastError(e, { fallback: errorText(code, detail) })',
    "toastError(e, { fallback: t('item.saveFailed', { error: backendErrorText(e, t) }) })",
    "toast.error(t('selection.copyMdFailed', { error: e instanceof Error ? e.message : String(e) }))",
    "if (String(r.reason).includes('busy')) continue",
    'throw new HandshakeError(`Failed to derive session key: ${(e as Error).message}`)',
  ]) assert.ok(!raw(line), line)
})
