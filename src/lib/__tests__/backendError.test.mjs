// Unit tests for lib/backendError.ts (coded Rust errors shown in the UI language).
// Run: node --test src/lib/__tests__/backendError.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { BACKEND_ERRORS, backendErrorMessage, backendErrorText, errorCode, modelBlockedMessage } from '../backendError.ts'
import { errorText } from '../featureGate.ts'

const read = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8')
const messages = (lang) => JSON.parse(read(`src/i18n/locales/${lang}/errors.json`))

// A `t` that echoes its key and params, so the tests see what was asked for.
const t = (key, params) => (params ? `${key} ${JSON.stringify(params)}` : key)

test('a coded error gives its message key', () => {
  assert.equal(
    backendErrorMessage('session_prompt_required: Enter a message to start the session.', t),
    'errors.sessionPromptRequired',
  )
  assert.equal(
    backendErrorMessage('gitlab_pat_missing: The GitLab account has no access token. Enter it again in Settings.', t),
    'errors.gitlabPatMissing',
  )
})

test('a Codex account in use gives its message key, in both languages', () => {
  assert.equal(
    backendErrorText('codex_account_in_use: A running session uses this Codex account. Stop it, then delete the account.', t),
    'errors.codexAccountInUse',
  )
  for (const lang of ['en', 'vi']) assert.ok(messages(lang).codexAccountInUse, lang)
})

test('a save outside any Project gives its message key, in both languages', () => {
  assert.equal(
    backendErrorText("write_root_not_allowed: Files can only be saved inside a Project folder or a worker's worktree.", t),
    'errors.writeRootNotAllowed',
  )
  for (const lang of ['en', 'vi']) assert.ok(messages(lang).writeRootNotAllowed, lang)
})

test('a Claude account in use gives its message key, in both languages', () => {
  assert.equal(
    backendErrorText('claude_account_in_use: A running session uses this Claude account. Stop it, then delete the account.', t),
    'errors.claudeAccountInUse',
  )
  for (const lang of ['en', 'vi']) assert.ok(messages(lang).claudeAccountInUse, lang)
})

test('a connector whose Claude account is gone gives its message key, in both languages', () => {
  assert.equal(
    backendErrorText('connector_account_missing: The Claude account of this connector no longer exists.', t),
    'errors.connectorAccountMissing',
  )
  for (const lang of ['en', 'vi']) assert.ok(messages(lang).connectorAccountMissing, lang)
})

test('a git / cloud account or a server in use gives its message key, in both languages', () => {
  const cases = {
    'git_account_in_use: A running session uses this account. Stop it, then delete the account.': 'gitAccountInUse',
    'cloud_account_in_use: A running session uses this account. Stop it, then delete the account.': 'cloudAccountInUse',
    'server_in_use: A running session uses this server. Stop it, then delete the server.': 'serverInUse',
    'cloud_account_ambiguous: 2 AWS accounts are enabled for this project and none is its default: "a", "b".': 'cloudAccountAmbiguous',
  }
  for (const [error, key] of Object.entries(cases)) {
    assert.equal(backendErrorText(error, t), `infraImpact.error.${key}`)
    for (const lang of ['en', 'vi']) {
      assert.ok(JSON.parse(read(`src/i18n/locales/${lang}/infraImpact.json`)).error[key], `${lang} ${key}`)
    }
  }
})

test('a missing Git Bash gives its message key, in both languages', () => {
  assert.equal(
    backendErrorMessage('git_bash_missing: Git Bash was not found. Install Git for Windows or set CLAUDE_CODE_GIT_BASH_PATH.', t),
    'errors.gitBashMissing',
  )
  for (const lang of ['en', 'vi']) assert.ok(messages(lang).gitBashMissing, lang)
})

test('a bad run history filter gives its message key, in both languages', () => {
  assert.equal(backendErrorMessage('schedule_firings_invalid_query: per_page', t), 'errors.scheduleFiringsInvalidQuery')
  for (const lang of ['en', 'vi']) assert.ok(messages(lang).scheduleFiringsInvalidQuery, lang)
})

test('a mode a paired device may not use gives its message key, without the quoted mode', () => {
  assert.equal(
    backendErrorMessage(
      "permission_mode_not_allowed: 'bypassPermissions' cannot be used for a session started or resumed from a paired device; pick auto, acceptEdits, plan or default",
      t,
    ),
    'errors.permissionModeNotAllowed',
  )
})

test('a refused resume of a session synced from the CLI gives its message key, in both languages', () => {
  assert.equal(
    backendErrorText('mirrored_fork_required: this session is synced from the CLI; fork it to continue in the app', t),
    'errors.mirroredForkRequired',
  )
  // The code alone decides: the English detail may be reworded.
  assert.equal(backendErrorMessage('mirrored_fork_required: anything', t), 'errors.mirroredForkRequired')
  for (const lang of ['en', 'vi']) assert.ok(messages(lang).mirroredForkRequired, lang)
})

test('the value the detail quotes goes to the message', () => {
  assert.equal(
    backendErrorMessage("run_type_not_startable: Run type 'rerun' cannot be started as a session.", t),
    'errors.runTypeNotStartable {"type":"rerun"}',
  )
})

test('any other error comes back as it was', () => {
  for (const err of [
    'run not found',
    'Error: session_prompt_required: x',
    'constructor: x',
    new Error('boom'),
  ]) {
    assert.equal(backendErrorMessage(err, t), null, String(err))
    assert.equal(backendErrorText(err, t), String(err))
  }
  assert.equal(backendErrorText('worker_not_startable: A worker cannot be started as a session.', t), 'errors.workerNotStartable')
})

test('the Remote relay and switch errors give their message keys, in both languages', () => {
  for (const [err, key] of [
    ['remote_relay_url_missing: relay URL is not configured', 'relayUrlMissing'],
    ['remote_relay_url_insecure: relay URL must start with wss:// (ws:// only for localhost)', 'relayUrlInsecure'],
    ['remote_auth_token_missing: relay auth token is not set (enable requires a token)', 'authTokenMissing'],
    ['remote_feature_off: Remote control is off. Turn it on in Settings > Features.', 'featureOff'],
  ]) {
    assert.equal(backendErrorText(err, t), `errors.remote.${key}`)
    for (const lang of ['en', 'vi']) assert.ok(messages(lang).remote[key], `${lang} ${key}`)
  }
})

test('every code has its message in en and vi, with the same params', () => {
  for (const { key, param } of Object.values(BACKEND_ERRORS)) {
    // `<namespace file>.<path>`: most live in errors.json.
    const [namespace, ...path] = key.split('.')
    for (const lang of ['en', 'vi']) {
      const file = JSON.parse(read(`src/i18n/locales/${lang}/${namespace}.json`))
      const text = path.reduce((node, part) => node?.[part], file)
      assert.equal(typeof text, 'string', `${lang} ${key}`)
      assert.equal(text.includes(`{${param}}`), Boolean(param), `${key}: {${param}}`)
    }
  }
})

test('every code is one the backend sends', () => {
  const rust = [
    'src-tauri/src/conductor/commands.rs',
    'src-tauri/src/commands/github.rs',
    'src-tauri/src/remote/permission_ceiling.rs',
    'src-tauri/src/remote/revoke.rs',
    'src-tauri/src/runs/account_snapshot.rs',
    'src-tauri/src/commands/runs/session_selection.rs',
    'src-tauri/src/commands/runs/preflight.rs',
    'src-tauri/src/runs/git_bash.rs',
    'src-tauri/src/runs/codex_bin.rs',
    'src-tauri/src/commands/codex_accounts/delete.rs',
    'src-tauri/src/commands/claude_accounts/delete.rs',
    'src-tauri/src/mcp_discovery/import_sync.rs',
    'src-tauri/src/runs/claude_bin.rs',
    'src-tauri/src/commands/translate_fallback.rs',
    'src-tauri/src/github_mentions/launch.rs',
    'src-tauri/src/github_mentions/mod.rs',
    'src-tauri/src/trash_kinds/shared.rs',
    'src-tauri/src/trash_kinds/repo.rs',
    'src-tauri/src/runs/project_trust.rs',
    'src-tauri/src/commands/infra_delete/mod.rs',
    'src-tauri/src/commands/files_write_root.rs',
    'src-tauri/src/commands/settings_backup/auto.rs',
    'src-tauri/src/runs/interrupted.rs',
    'src-tauri/src/commands/stats.rs',
    'src-tauri/src/schedules/mod.rs',
    'src-tauri/src/schedules/runner.rs',
    'src-tauri/src/schedules/firings.rs',
    'src-tauri/src/schedules/pins.rs',
    'src-tauri/src/schedules/catch_up.rs',
    'src-tauri/src/schedules/approve.rs',
    'src-tauri/src/schedules/start_error.rs',
    'src-tauri/src/remote/mod.rs',
  ].map(read).join('\n')
  for (const code of Object.keys(BACKEND_ERRORS)) {
    if (code === 'mirrored_fork_required') continue // its own test below
    if (code === 'cloud_account_ambiguous') continue // a marker const, checked below
    if (code.startsWith('calendar_')) continue // the prefix of a code, checked below
    if (code.startsWith('schedule_missed_')) continue // a bare `message_code`, checked below
    assert.ok(rust.includes(`"${code}: `), code)
  }
  // Calendar write errors are `<code>: <detail>` with the code named per error kind.
  const calendar = read('src-tauri/src/commands/gcalendar_error.rs')
  for (const code of Object.keys(BACKEND_ERRORS).filter((c) => c.startsWith('calendar_'))) {
    assert.match(calendar, new RegExp(`=> "${code}",`), code)
  }
  assert.match(calendar, /format!\("\{\}: \{\}", self\.code\.write_code\(\), self\.message\)/)
  assert.match(read('src-tauri/src/commands/runs/start.rs'), /\.ok_or\(crate::conductor::commands::SESSION_PROMPT_REQUIRED\)\?/)
  assert.match(read('src-tauri/src/runs/broker/git_pick.rs'), /CLOUD_ACCOUNT_AMBIGUOUS: &str = "cloud_account_ambiguous";/)
  const catchUp = read('src-tauri/src/schedules/catch_up.rs')
  for (const code of Object.keys(BACKEND_ERRORS).filter((c) => c.startsWith('schedule_missed_'))) {
    assert.match(catchUp, new RegExp(`: &str = "${code}";`), code)
  }
})

// The resume / start guard for synced sessions comes in its own change; until
// it is on this branch there is no file to read.
const MIRRORED_GUARD = 'src-tauri/src/runs/mirrored_guard.rs'
test('mirrored_fork_required is the code the synced-session guard sends', {
  skip: !existsSync(new URL(`../../../${MIRRORED_GUARD}`, import.meta.url)) && 'guard not on this branch yet',
}, () => {
  assert.ok(read(MIRRORED_GUARD).includes('"mirrored_fork_required: '))
})

test('the three places that reached the UI no longer answer in Vietnamese', () => {
  const vietnamese = /[ăâđêôơưạảấầẩẫậắằẳẵặẹẻẽếềểễệỉịọỏốồổỗộớờởỡợụủứừửữựỳỵỷỹ]/i
  const sources = {
    'src-tauri/src/conductor/commands.rs': /fn start_conductor\([\s\S]*?\n}\n/,
    'src-tauri/src/commands/github.rs': /async fn gitlab_client_for\([\s\S]*?\n}\n/,
    'src-tauri/src/commands/runs/start.rs': /let prompt = if is_session \{[\s\S]*?\} else if/,
  }
  for (const [path, block] of Object.entries(sources)) {
    const body = read(path).match(block)?.[0]
    assert.ok(body, path)
    const strings = body.match(/"(?:[^"\\]|\\.)*"/g) ?? []
    assert.deepEqual(strings.filter((s) => vietnamese.test(s)), [], path)
  }
})

test('the stores show these errors through the map', () => {
  const runs = read('src/stores/runs.ts')
  for (const cmd of ['fetch_issue', 'fetch_pr', 'refetch_run']) {
    const call = runs.slice(runs.indexOf(`invoke<RunRecord>('${cmd}'`))
    assert.match(call.slice(0, 500), /\.catch\(\s*\(e\) => \{\s*throw localizedError\(e\)/, cmd)
  }
  assert.match(runs, /return modelBlockedMessage\(e, i18n\.global\.t\) \?\? localizedError\(e\)/, 'start_run / resume_run')
  const conductor = read('src/stores/conductor.ts')
  const start = conductor.slice(conductor.indexOf("invoke<ConductorStarted>('start_conductor'"))
  assert.match(start.slice(0, 900), /throw backendErrorMessage\(e, i18n\.global\.t\) \?\? e/)
})

test('both engines out of quota gives its message with the reset time, in both languages', () => {
  assert.equal(
    backendErrorMessage("translate_quota_exhausted: Claude and Codex are both out of quota. Try again after '14:30'.", t),
    'errors.translateQuotaExhausted {"time":"14:30"}',
  )
  assert.equal(
    backendErrorMessage('translate_quota_exhausted_no_reset: Claude and Codex are both out of quota.', t),
    'errors.translateQuotaExhaustedNoReset',
  )
  assert.equal(
    backendErrorMessage("translate_quota_blocked: Claude is out of quota and Codex could not start. Try again after '09:05'.", t),
    'errors.translateQuotaBlocked {"time":"09:05"}',
  )
  assert.equal(
    backendErrorMessage('translate_quota_blocked_no_reset: Codex is out of quota and Claude could not start.', t),
    'errors.translateQuotaBlockedNoReset',
  )
  for (const lang of ['en', 'vi']) {
    assert.match(messages(lang).translateQuotaBlocked, /\{time\}/, lang)
    assert.ok(messages(lang).translateQuotaBlockedNoReset, lang)
    assert.match(messages(lang).translateQuotaExhausted, /\{time\}/, lang)
    assert.ok(messages(lang).translateQuotaExhaustedNoReset, lang)
  }
})

test('a name a live item already uses blocks a restore, in both languages', () => {
  assert.equal(
    backendErrorText(
      "trash_name_taken: 'Terse' is already used by an item that is not in the Trash. Rename or delete that one, then restore again.",
      t,
    ),
    'errors.trashNameTaken {"name":"Terse"}',
  )
  for (const lang of ['en', 'vi']) assert.match(messages(lang).trashNameTaken, /\{name\}/, lang)
})

test('a name an item in the Trash holds blocks a create, in both languages', () => {
  assert.equal(
    backendErrorText(
      "trash_name_in_trash: 'github' belongs to an item in the Trash. Restore it or delete it permanently first.",
      t,
    ),
    'errors.trashNameInTrash {"name":"github"}',
  )
  for (const lang of ['en', 'vi']) assert.match(messages(lang).trashNameInTrash, /\{name\}/, lang)
})

test('the import screens show a failed outcome through the map', () => {
  // An import onto a name in the Trash fails with that code in the outcome, not a thrown error.
  const found = read('src/components/settings/McpFoundDetail.vue')
  assert.match(found, /undefined, backendErrorText\(outcome\?\.message \?\? /)
  const dialog = read('src/components/import/ConfigImportDialog.vue')
  assert.match(dialog, /return backendErrorText\(o\.message \?\? /)
})

test('a repo whose project is in the Trash asks for the project first, in both languages', () => {
  assert.equal(
    backendErrorText(
      "trash_project_in_trash: 'shop' is in the Trash. Restore the project first, then this item.",
      t,
    ),
    'errors.trashProjectInTrash {"name":"shop"}',
  )
  for (const lang of ['en', 'vi']) assert.match(messages(lang).trashProjectInTrash, /\{name\}/, lang)
})

test('a quoted name with an apostrophe is kept whole', () => {
  assert.equal(
    backendErrorMessage("trash_name_taken: 'Bob's style' is already used by an item that is not in the Trash.", t),
    `errors.trashNameTaken ${JSON.stringify({ name: "Bob's style" })}`,
  )
})

test('a run refused for its project: trashed names the project, a missing folder its path', () => {
  assert.equal(
    backendErrorMessage("project_trashed: project 'Shop' is in the Trash. Restore it to run sessions.", t),
    'errors.projectTrashed {"project":"Shop"}',
  )
  assert.equal(
    backendErrorText(
      "project_folder_missing: the project folder 'C:\\work\\shop' no longer exists. Open the project settings to fix it.",
      t,
    ),
    'errors.projectFolderMissing {"path":"C:\\\\work\\\\shop"}',
  )
  for (const lang of ['en', 'vi']) {
    assert.match(messages(lang).projectTrashed, /\{project\}/, lang)
    assert.match(messages(lang).projectFolderMissing, /\{path\}/, lang)
  }
})

test('a project name or folder with an apostrophe is quoted whole', () => {
  assert.equal(
    backendErrorMessage("project_trashed: project 'Bob's shop' is in the Trash. Restore it to run sessions.", t),
    `errors.projectTrashed {"project":"Bob's shop"}`,
  )
  assert.equal(
    backendErrorMessage(
      "project_folder_missing: the project folder '/Users/me/Bob's site' no longer exists. Open the project settings to fix it.",
      t,
    ),
    `errors.projectFolderMissing {"path":"/Users/me/Bob's site"}`,
  )
})

test('a start refused over the project settings gives its message key, in both languages', () => {
  assert.equal(
    backendErrorText('project_settings_untrusted: {"keys":["env"],"files":[".claude/settings.json"]}', t),
    'errors.projectSettingsUntrusted',
  )
  assert.equal(
    backendErrorText("project_settings_changed: The project's Claude settings changed after they were shown.", t),
    'errors.projectSettingsChanged',
  )
  for (const lang of ['en', 'vi']) {
    const trust = JSON.parse(read(`src/i18n/locales/${lang}/projectTrust.json`))
    for (const key of ['title', 'message', 'trust', 'decline', 'broad', 'more', 'envNote']) assert.ok(trust[key], `${lang} ${key}`)
    // The dialog lists files and keys under the message (projectTrustDetails).
    assert.doesNotMatch(trust.message, /\{files\}|\{keys\}/, lang)
    assert.match(trust.more, /\{n\}/, lang)
  }
})

test('an import refused because the safety backup failed gives its reason, in both languages', () => {
  const err =
    "safety_backup_failed: '/Users/O'Brien/Backups: No such file or directory (os error 2)' " +
    'Nothing was imported: the current settings could not be backed up first.'
  assert.equal(
    backendErrorText(err, t),
    'errors.safetyBackupFailed {"reason":"/Users/O\'Brien/Backups: No such file or directory (os error 2)"}',
  )
  // The import toast's detail line (toastError → errorText) is the same translated reason.
  assert.equal(errorText(err, t), backendErrorText(err, t))
  for (const lang of ['en', 'vi']) assert.match(messages(lang).safetyBackupFailed ?? '', /\{reason\}/, lang)
})

test('a resume that ran but did not send shows its own message, in both languages', () => {
  const err =
    "interrupted_send_failed: The session resumed, but its message was not sent: 'Usage is over' " +
    'Send it a message yourself.'
  assert.equal(backendErrorText(err, t), 'errors.interruptedSendFailed {"error":"Usage is over"}')
  for (const lang of ['en', 'vi']) assert.match(messages(lang).interruptedSendFailed ?? '', /\{error\}/, lang)
  // The usual send failure, the budget guard, is translated inside the sentence too.
  const budget =
    "interrupted_send_failed: The session resumed, but its message was not sent: 'BUDGET_EXCEEDED: claude usage at 96% of the weekly limit' " +
    'Send it a message yourself.'
  assert.equal(backendErrorText(budget, t), 'errors.interruptedSendFailed {"error":"errors.budgetExceeded"}')
  assert.equal(backendErrorText('BUDGET_EXCEEDED: claude usage at 96% of the weekly limit', t), 'errors.budgetExceeded')
  for (const lang of ['en', 'vi']) assert.ok(messages(lang).budgetExceeded, lang)
})

test('a busy database or a feature turned off reads as the feature message', () => {
  assert.equal(backendErrorText('database_busy: pool timed out', t), 'features.error.busy')
  assert.equal(
    backendErrorText('feature_disabled: productivity.notes', t),
    'features.error.disabled {"name":"features.prop.productivity.notes"}',
  )
  // The coded-error map itself is unchanged: these two are not in it.
  assert.equal(backendErrorMessage('database_busy: pool timed out', t), null)
  for (const err of [
    'database_busy: pool timed out',
    'feature_disabled: productivity.notes',
    'worker_not_startable: A worker cannot be started as a session.',
    'run not found',
  ]) assert.equal(errorText(err, t), backendErrorText(err, t), err)
})

test('the feature messages load without an import cycle', () => {
  // featureGate.ts imports backendError.ts, so backendError.ts reads the feature refusals
  // from a module that imports nothing.
  assert.doesNotMatch(read('src/lib/featureErrors.ts'), /^import /m)
  assert.match(read('src/lib/backendError.ts'), /from '\.\/featureErrors\.ts'/)
  assert.doesNotMatch(read('src/lib/backendError.ts'), /featureGate/)
  // Same for the model refusals it reads from enabledModels.ts.
  assert.doesNotMatch(read('src/lib/enabledModels.ts'), /^import /m)
})

test('errorCode splits a coded error and keeps any other message whole', () => {
  assert.deepEqual(errorCode('trash_name_taken: x'), { code: 'trash_name_taken', detail: 'x' })
  assert.deepEqual(errorCode(new Error('plain')), { code: null, detail: 'plain' })
})

test('a calendar write error reads as the sentence of its code, in both languages', () => {
  const cases = {
    'calendar_auth: Update event rejected: HTTP 401 Unauthorized': 'calendarAuth',
    'calendar_scope: Update event rejected: HTTP 403 Forbidden, reason insufficientPermissions': 'calendarScope',
    'calendar_rate_limit: Create event rejected: HTTP 403 Forbidden, reason rateLimitExceeded': 'calendarRateLimit',
    'calendar_network: Delete event request failed: request failed: error sending request': 'calendarNetwork',
    'calendar_failed: Update event rejected: HTTP 400 Bad Request: Invalid start time.': 'calendarFailed',
  }
  const en = messages('en')
  const vi = messages('vi')
  const real = (lang) => (key) => (lang === 'en' ? en : vi)[key.replace(/^errors\./, '')]
  for (const [error, key] of Object.entries(cases)) {
    assert.equal(backendErrorText(error, t), `errors.${key}`, error)
    assert.equal(backendErrorText(error, real('en')), en[key], `en ${key}`)
    assert.equal(backendErrorText(error, real('vi')), vi[key], `vi ${key}`)
    assert.ok(en[key] && vi[key], key)
  }
  assert.equal(vi.calendarRateLimit, 'Google đang giới hạn số lần gọi, thử lại sau ít phút.')
  assert.equal(en.calendarRateLimit, 'Google is limiting how often we can call it. Try again in a few minutes.')
  // An uncoded error is still shown as it came.
  assert.equal(backendErrorText('Account not found.', t), 'Account not found.')
})

// The schedule screen (row, toggle / Run now toasts, failure notice) shows these through backendErrorText.
// In errors.json: backendError.ts is in the phone's graph too, which loads only its own namespaces.
// An uncoded start error as the runner codes it (`schedules::start_error`); its path must not reach the screen.
const START_FAILED = 'schedule_start_failed: Failed to spawn sidecar (/opt/node/bin/node): No such file or directory'
const SCHEDULE_ERRORS = {
  'schedule_last_running: The session this schedule opened last time is still running.': 'errors.scheduleLastRunning',
  'schedule_last_check_failed: Could not check whether the last session is still running.': 'errors.scheduleLastCheckFailed',
  'schedule_no_time_left: This schedule has no time left to run (a one-time schedule in the past?).': 'errors.scheduleNoTimeLeft',
  'schedule_proposed_unsaved: Save the proposed schedule before running it.': 'errors.scheduleProposedUnsaved',
  'schedule_proposed_unsaved: This schedule was proposed by an agent: switch it on from its card, or open it and save it first.': 'errors.scheduleProposedUnsaved',
  'schedule_not_proposed: This schedule is not a proposal any more: it was already reviewed.': 'errors.scheduleNotProposed',
  'schedule_weekdays_invalid: Weekdays must be 0 (Sunday) … 6 (Saturday), at least one.': 'errors.scheduleWeekdaysInvalid',
  'schedule_not_found: This schedule no longer exists (deleted, or in the Trash).': 'errors.scheduleNotFound',
  'schedule_project_not_found: The project of this schedule no longer exists. Pick another project.': 'errors.scheduleProjectNotFound',
  [START_FAILED]: 'errors.scheduleStartFailed',
}
const lookup = (lang, ns) => {
  const file = JSON.parse(read(`src/i18n/locales/${lang}/${ns}.json`))
  return (key, params) => {
    const text = key.split('.').slice(1).reduce((node, part) => node?.[part], file)
    return Object.entries(params ?? {}).reduce((out, [k, v]) => out.replaceAll(`{${k}}`, String(v)), text)
  }
}
const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-/i

// A `missed` run history row keeps only its code; the history shows it as `${message_code}: ${message}`.
test('the reasons of a missed slot read in the UI language, in both languages', () => {
  const reasons = {
    schedule_missed_too_late: 'errors.scheduleMissedTooLate',
    schedule_missed_skip: 'errors.scheduleMissedSkip',
    schedule_missed_caught_up: 'errors.scheduleMissedCaughtUp',
    schedule_missed_in_trash: 'errors.scheduleMissedInTrash',
    schedule_missed_feature_off: 'errors.scheduleMissedFeatureOff',
  }
  for (const [code, key] of Object.entries(reasons)) {
    for (const message of ['', 'null']) assert.equal(backendErrorText(`${code}: ${message}`, t), key, `${code}: ${message}`)
    const texts = ['en', 'vi'].map((lang) => backendErrorText(`${code}: `, lookup(lang, 'errors')))
    for (const text of texts) assert.ok(text.trim() && !text.includes('_'), `${code}: ${text}`)
    assert.notEqual(texts[0], texts[1], `${code} is translated`)
  }
  assert.equal(backendErrorText('schedule_missed_in_trash: ', lookup('vi', 'errors')), 'Lịch đang nằm trong Thùng rác')
})

test('a refused catch-up policy reads in the UI language and names the value', () => {
  const err = "schedule_catch_up_invalid: Unknown catch-up policy 'later'. Pick within_2h, always or skip."
  assert.equal(backendErrorText(err, t), 'errors.scheduleCatchUpInvalid {"policy":"later"}')
  for (const lang of ['en', 'vi']) {
    const text = backendErrorText(err, lookup(lang, 'errors'))
    assert.ok(text.includes('later') && !text.includes('schedule_catch_up_invalid'), `${lang}: ${text}`)
  }
  assert.match(read('src-tauri/src/schedules/catch_up.rs'), /"schedule_catch_up_invalid: Unknown catch-up policy '\{policy\}'/)
})

test('the schedule messages read in the UI language, with no id', () => {
  for (const [error, key] of Object.entries(SCHEDULE_ERRORS)) {
    assert.equal(backendErrorText(error, t), key, error)
    for (const lang of ['en', 'vi']) {
      const text = backendErrorText(error, lookup(lang, 'errors'))
      assert.equal(typeof text, 'string', `${lang} ${key}`)
      assert.ok(text.trim() && !text.includes('_') && !UUID.test(text), `${lang} ${key}: ${text}`)
    }
  }
  assert.equal(backendErrorText(Object.keys(SCHEDULE_ERRORS)[0], lookup('vi', 'errors')), 'Session lần trước vẫn đang chạy')
  for (const lang of ['en', 'vi']) assert.ok(!backendErrorText(START_FAILED, lookup(lang, 'errors')).includes('/opt/'), lang)
})

test('a run whose saved account is gone names the engine, in both languages', () => {
  for (const engine of ['claude', 'codex']) {
    const error = `session_account_missing: The '${engine}' account saved on this run no longer exists.`
    const name = { claude: 'Claude', codex: 'Codex' }[engine]
    assert.equal(backendErrorText(error, t), `errors.sessionAccountMissing {"engine":"${name}"}`)
    for (const lang of ['en', 'vi']) {
      const text = backendErrorText(error, lookup(lang, 'errors'))
      assert.ok(text.includes(name) && !text.includes('{engine}'), `${lang}: ${text}`)
    }
  }
  // Both runtime resolvers send the same code as the pre-start check.
  for (const engine of ['claude', 'codex']) {
    assert.ok(read(`src-tauri/src/commands/${engine}_accounts.rs`).includes(`"session_account_missing: The '${engine}' account`), engine)
  }
})

test('a model turned off reads in the UI language through backendErrorText, project included', () => {
  const off = 'model_disabled:gpt-5: Model gpt-5 is turned off in Settings › Model. Turn it on or pick another model.'
  const offDefault =
    'model_default_disabled:opus: Model opus is the default model for new sessions but is turned off in Settings › Model. Change it in Settings › Defaults for new sessions.'
  const offProject = 'model_disabled:gpt-5: Model gpt-5 is turned off for project "Shop" (Project › Model). Turn it on there or pick another model.'
  assert.equal(backendErrorText(off, t), 'run.errors.modelDisabled {"model":"gpt-5"}')
  assert.equal(backendErrorText(offDefault, t), 'run.errors.modelDefaultDisabled {"model":"opus"}')
  assert.equal(backendErrorText(offProject, t), 'run.errors.modelDisabledProject {"model":"gpt-5","project":"Shop"}')
  assert.equal(modelBlockedMessage(new Error(off), t), 'run.errors.modelDisabled {"model":"gpt-5"}')
  assert.equal(modelBlockedMessage('session_no_model: x', t), null)
  for (const lang of ['en', 'vi']) {
    const errors = JSON.parse(read(`src/i18n/locales/${lang}/run.json`)).errors
    for (const key of ['modelDisabled', 'modelDefaultDisabled', 'modelDisabledProject']) assert.ok(errors[key], `${lang} ${key}`)
  }
})

test('a schedule save refused for its engine or pins reads in the UI language, in both languages', () => {
  const cases = {
    "schedule_engine_invalid: Unknown engine 'gpt'. Pick Claude or Codex.": 'errors.scheduleEngineInvalid {"engine":"gpt"}',
    'schedule_account_invalid: The Codex account picked for this schedule does not exist. Pick another account or follow the Project.':
      'errors.scheduleAccountInvalid',
    "schedule_effort_invalid: Effort 'max' does not work with Codex. Pick another level or follow the Project.":
      'errors.scheduleEffortInvalid {"effort":"max"}',
  }
  for (const [error, want] of Object.entries(cases)) assert.equal(backendErrorText(error, t), want)
  for (const lang of ['en', 'vi']) {
    assert.match(messages(lang).scheduleEngineInvalid ?? '', /\{engine\}/, lang)
    assert.ok(messages(lang).scheduleAccountInvalid, lang)
    assert.match(messages(lang).scheduleEffortInvalid ?? '', /\{effort\}/, lang)
  }
})

// Every code that quotes an engine id names it as the UI does: "Claude", not "claude".
test('a coded error that quotes an engine shows its display name', () => {
  const coded = Object.entries(BACKEND_ERRORS).filter(([, e]) => e.param === 'engine')
  assert.deepEqual(coded.map(([code]) => code).sort(), [
    'schedule_engine_invalid', 'session_account_missing', 'session_engine_locked', 'session_engine_unknown', 'session_no_model',
  ])
  for (const [code, { key }] of coded) {
    assert.equal(backendErrorMessage(`${code}: The 'claude' engine.`, t), `${key} {"engine":"Claude"}`, code)
    assert.equal(backendErrorMessage(`${code}: The 'codex' engine.`, t), `${key} {"engine":"Codex"}`, code)
    // Any other id is kept as it came: the message is about that unknown engine.
    assert.equal(backendErrorMessage(`${code}: The 'gemini' engine.`, t), `${key} {"engine":"gemini"}`, code)
    assert.equal(backendErrorMessage(`${code}: The 'constructor' engine.`, t), `${key} {"engine":"constructor"}`, code)
  }
  assert.equal(
    backendErrorText("session_no_model: No model is available for 'claude' on this account. Sign in or scan models in Settings › Model.", lookup('en', 'errors')),
    'No model is available for Claude on this account. Sign in or scan models in Settings › Model.',
  )
  // Other params keep their value as it came.
  assert.equal(backendErrorMessage("session_model_unavailable: Model 'claude' is gone.", t), 'errors.sessionModelUnavailable {"model":"claude"}')
})
