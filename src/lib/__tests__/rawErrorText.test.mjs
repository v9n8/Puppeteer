// Error toasts and inline banners show the error in the UI language: a toast gets a
// translated "what failed" line with the error as its detail (toastError with
// `summary`, or toast.error(summary, …, backendErrorText(e, t)) outside setup), and a
// banner shows backendErrorText(e, t). The raw error text alone is what this scan
// rejects. Static, like settingsErrorToasts.test.mjs: the repo has no mount tests.
// Extend: append the files (paths from src/) of a newly covered area to SCOPES; a path
// ending in `/` covers every .ts and .vue file under that folder. The first shapes
// (BASIC_PATTERNS: a raw toast or banner) are rejected in every file of src/.
// Run: node --test src/lib/__tests__/rawErrorText.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'

const SCOPES = [
  // Views, projects, library, trash and the screens around them.
  'App.vue',
  'components/PermissionPrompt.vue',
  'components/ProjectSessionDefaults.vue',
  'components/ProjectSwitcher.vue',
  'components/QuickCaptureForm.vue',
  'components/TranslatePopover.vue',
  'components/WorkspaceTabs.vue',
  'components/board/useBoardGroupDrop.ts',
  'components/board/useBoardRunActions.ts',
  'components/items/RegularNoteDetail.vue',
  'components/library/LibraryConfigDetail.vue',
  'components/library/LibraryEntryDetail.vue',
  'components/library/LibraryMaterializeDialog.vue',
  'components/library/SkillProposals.vue',
  'components/processes/QuitProcessesDialog.vue',
  'components/processes/WorktreeScriptLogModal.vue',
  'components/projects/ProjectAccounts.vue',
  'components/projects/ProjectConflicts.vue',
  'components/projects/ProjectDetailPane.vue',
  'components/projects/ProjectFlags.vue',
  'components/projects/ProjectHealthCard.vue',
  'components/projects/ProjectLibrary.vue',
  'components/projects/ProjectMcp.vue',
  'components/projects/ProjectModels.vue',
  'components/projects/ProjectOverview.vue',
  'components/projects/ProjectServers.vue',
  'components/projects/ProjectSharedFlagRow.vue',
  'components/projects/ProjectSlackDm.vue',
  'components/projects/ProjectWorktreeScripts.vue',
  'components/stats/StorageCleanupDialog.vue',
  'components/trash/useTrashActions.ts',
  'composables/useRunArchiveAction.ts',
  'composables/useUpdateCheck.ts',
  'lib/fileActions.ts',
  'lib/sentRunRefOpen.ts',
  'lib/undoToast.ts',
  'views/LibraryView.vue',
  'views/PrInboxView.vue',
  'views/ProjectsView.vue',
  'views/ServersView.vue',
  'views/StatsView.vue',
  'views/TrashView.vue',
  // Sessions, files, MCP, servers and Slack.
  'components/FileViewer.vue',
  'components/fileViewer/',
  'components/files/',
  'components/mcp/',
  'components/servers/',
  'components/sessions/',
  'components/slack/',
  // Stores and the remaining Settings screens.
  'components/AwsProfilePicker.vue',
  'components/AzureAccountsSettings.vue',
  'components/FeaturesSettings.vue',
  'components/InboxApiSettings.vue',
  'components/flags/FlagEditorModal.vue',
  'components/running/',
  'components/settings/AddAccountDialog.vue',
  'components/settings/AwsAccountsSettings.vue',
  'components/settings/AwsProfileImport.vue',
  'components/settings/EngineAccountsCard.vue',
  'components/settings/FlagsSettings.vue',
  'components/settings/GithubAccountsSettings.vue',
  'components/settings/GitlabAccountsSettings.vue',
  'components/settings/GoogleAccountsSettings.vue',
  'components/settings/MemorySettings.vue',
  'components/settings/ResponseStyleModal.vue',
  'components/settings/useAccountLogin.ts',
  'components/settings/useGoogleOauth.ts',
  'composables/useMcpHealth.ts',
  'stores/',
]

const BASIC_PATTERNS = [
  // A toast whose only line is the raw error.
  /toast\.error\(String\(/,
  // toastError's fallback replaces the translated summary with the raw error.
  /fallback:\s*String\((?:e|err|error)\)/,
  // A banner set to the raw error; `String(e) === 'busy'` is a comparison, not display.
  /(?:\.value|\]|\.error)\s*=\s*String\((?:e|err|error)\)(?!\s*===)/,
  // A per-row banner map entry set to the raw error (`{ ...errors, [key]: String(e) }`).
  /\[\w+\]:\s*String\((?:e|err|error)\)/,
]

const RAW_ERROR_PATTERNS = [
  ...BASIC_PATTERNS,
  // A ternary whose other arm is the raw error alone (`code ? t(…) : String(e)`);
  // the `)` before the `:` keeps `t('…', { error: String(e) })` out.
  /\?[^:?]*\)\s*:\s*String\((?:e|err|error)\)/,
  // A state object whose `error` field a template shows; `t('…', { error: String(e) })`
  // closes its params with `})`, which the lookahead leaves out.
  /\berror:\s*String\((?:e|err|error)\)\s*\}(?!\s*\))/,
  // A notice or result object whose `text` / `message` field a template shows.
  /\b(?:text|message):\s*String\((?:e|err|error)\)/,
  // A toast whose only line is the error, translated only when it has a code.
  /toast\.error\((?:backendErrorText|errorText)\(/,
  // A settled promise's raw rejection, kept for a message (`String(r.reason)`); a check
  // such as `String(r.reason).includes(…)` goes on with `.` and is left out.
  /String\(\w+\.reason\)(?!\.)/,
  // A state entry patched with the raw error (`Object.assign(entry, { error: String(e) })`).
  /Object\.assign\(.*\berror:\s*String\((?:e|err|error)\)/,
  // A result message set to the raw error; `const message = String(e)` only declares it.
  /(?<!(?:const|let|var)\s+)\bmessage\s*=\s*String\((?:e|err|error)\)/,
  // A failed outcome's raw error as a toast's only line.
  /toast\.error\(\w+\.error\)/,
]

// Hits another change fixes on its own (the side chat's open error); remove the entry with it.
const PENDING = new Set(['components/sessions/useSideChat.ts: now.error = msg ? t(msg) : String(e)'])

// Raw text kept on purpose: never shown as is.
const KEPT = new Set([
  // Translated when read, by localizedError (a store with a translating getter follows it).
  'stores/modelCatalog.ts: thrown.value = String(e)',
  // Only compared with 'unsupported' (lib/windowThumbs.ts shouldShowBanner), never shown.
  'stores/openWindows.ts: res = { label, error: String(e) }',
])
const skipped = (path, line) => PENDING.has(`${path}: ${line.trim()}`) || KEPT.has(`${path}: ${line.trim()}`)

const src = (path) => new URL(`../../${path}`, import.meta.url)
const read = (path) => readFileSync(src(path), 'utf8')
const files = (scope) => scope && !scope.endsWith('/') ? [scope]
  : readdirSync(src(scope), { recursive: true }).filter((f) => /\.(ts|vue)$/.test(f)).sort().map((f) => scope + f.replaceAll('\\', '/'))
const isComment = (line) => /^\s*(?:\/\/|\*|\/\*)/.test(line)

test('covered files show no raw error text in toasts or banners', () => {
  const hits = []
  for (const path of SCOPES.flatMap(files)) {
    read(path).split('\n').forEach((line, i) => {
      if (skipped(path, line)) return
      if (RAW_ERROR_PATTERNS.some((re) => re.test(line))) hits.push(`${path}:${i + 1}: ${line.trim()}`)
    })
  }
  assert.deepEqual(hits, [])
})

test('no file in src shows a raw error as a toast or banner', () => {
  const hits = []
  for (const path of files('').filter((f) => !f.startsWith('lib/__tests__/'))) {
    read(path).split('\n').forEach((line, i) => {
      if (isComment(line) || skipped(path, line)) return
      if (BASIC_PATTERNS.some((re) => re.test(line))) hits.push(`${path}:${i + 1}: ${line.trim()}`)
    })
  }
  assert.deepEqual(hits, [])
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
  ]) assert.ok(raw(line), line)
  for (const line of [
    "toastError(e, { summary: t('library.saveFailed') })",
    "toast.error(t('prInbox.bulk.itemFailed', { repo, number, error: String(e) }))",
    "toastError(e, { fallback: t('run.sendFailed', { error: String(e) }) })",
    "actionMsg.value = t('stats.action.backfillFailed', { error: String(e) })",
    "error.value = String(e) === 'busy' ? t('storageCleanup.busy') : t('storageCleanup.failed')",
    'const message = String(e)',
    "if (String(r.reason).includes('busy')) continue",
  ]) assert.ok(!raw(line), line)
})
