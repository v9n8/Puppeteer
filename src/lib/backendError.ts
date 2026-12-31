import { modelBlockedError } from './enabledModels.ts'
import { featureErrorMessage } from './featureErrors.ts'

/**
 * Backend errors that come coded, `<code>: <English detail>`, shown in the UI
 * language. The detail is what a caller without this map (logs, an older
 * window) still reads. Feature refusals and a busy database come first
 * (featureErrors.ts).
 */

type Translate = (key: string, params?: Record<string, unknown>) => string

interface CodedError {
  /** i18n key of the message. */
  key: string
  /** Name the message gives the value the detail quotes ('…'), if it takes one. */
  param?: string
  /** The quoted value is itself a backend error: shown through {@link backendErrorText}. */
  nested?: boolean
}

export const BACKEND_ERRORS: Readonly<Record<string, CodedError>> = {
  session_selection_changed: { key: 'errors.selectionChanged' },
  session_engine_locked: { key: 'errors.sessionEngineLocked', param: 'engine' },
  session_engine_unknown: { key: 'errors.sessionEngineUnknown', param: 'engine' },
  session_model_unavailable: { key: 'errors.sessionModelUnavailable', param: 'model' },
  session_no_model: { key: 'errors.sessionNoModel', param: 'engine' },
  session_account_lacks_model: { key: 'errors.sessionAccountLacksModel', param: 'model' },
  session_account_missing: { key: 'errors.sessionAccountMissing', param: 'engine' },
  session_prompt_required: { key: 'errors.sessionPromptRequired' },
  schedule_engine_invalid: { key: 'errors.scheduleEngineInvalid', param: 'engine' },
  schedule_mode_invalid: { key: 'errors.scheduleModeInvalid', param: 'mode' },
  schedule_weekdays_invalid: { key: 'errors.scheduleWeekdaysInvalid' },
  schedule_account_invalid: { key: 'errors.scheduleAccountInvalid' },
  schedule_effort_invalid: { key: 'errors.scheduleEffortInvalid', param: 'effort' },
  project_trashed: { key: 'errors.projectTrashed', param: 'project' },
  project_folder_missing: { key: 'errors.projectFolderMissing', param: 'path' },
  worker_not_startable: { key: 'errors.workerNotStartable' },
  run_type_not_startable: { key: 'errors.runTypeNotStartable', param: 'type' },
  gitlab_account_missing: { key: 'errors.gitlabAccountMissing' },
  gitlab_account_not_found: { key: 'errors.gitlabAccountNotFound' },
  gitlab_pat_missing: { key: 'errors.gitlabPatMissing' },
  codex_cli_missing: { key: 'errors.codexCliMissing' },
  codex_cli_override_missing: { key: 'errors.codexCliOverrideMissing' },
  codex_npm_incomplete: { key: 'errors.codexNpmIncomplete' },
  codex_account_in_use: { key: 'errors.codexAccountInUse' },
  claude_account_in_use: { key: 'errors.claudeAccountInUse' },
  connector_account_missing: { key: 'errors.connectorAccountMissing' },
  git_account_in_use: { key: 'infraImpact.error.gitAccountInUse' },
  cloud_account_in_use: { key: 'infraImpact.error.cloudAccountInUse' },
  server_in_use: { key: 'infraImpact.error.serverInUse' },
  cloud_account_ambiguous: { key: 'infraImpact.error.cloudAccountAmbiguous' },
  claude_cli_missing: { key: 'errors.claudeCliMissing' },
  claude_cli_override_missing: { key: 'errors.claudeCliOverrideMissing' },
  git_bash_missing: { key: 'errors.gitBashMissing' },
  permission_mode_not_allowed: { key: 'errors.permissionModeNotAllowed' },
  translate_quota_exhausted: { key: 'errors.translateQuotaExhausted', param: 'time' },
  translate_quota_exhausted_no_reset: { key: 'errors.translateQuotaExhaustedNoReset' },
  translate_quota_blocked: { key: 'errors.translateQuotaBlocked', param: 'time' },
  translate_quota_blocked_no_reset: { key: 'errors.translateQuotaBlockedNoReset' },
  repo_not_mapped: { key: 'errors.mentionRepoNotMapped' },
  discussion_no_ai: { key: 'errors.mentionDiscussionNoAi' },
  check_in_progress: { key: 'errors.mentionCheckInProgress' },
  mention_not_found: { key: 'errors.mentionNotFound' },
  invalid_mention_key: { key: 'errors.mentionInvalidKey' },
  mirrored_fork_required: { key: 'errors.mirroredForkRequired' },
  trash_name_taken: { key: 'errors.trashNameTaken', param: 'name' },
  trash_name_in_trash: { key: 'errors.trashNameInTrash', param: 'name' },
  trash_project_in_trash: { key: 'errors.trashProjectInTrash', param: 'name' },
  project_settings_untrusted: { key: 'errors.projectSettingsUntrusted' },
  project_settings_changed: { key: 'errors.projectSettingsChanged' },
  write_root_not_allowed: { key: 'errors.writeRootNotAllowed' },
  safety_backup_failed: { key: 'errors.safetyBackupFailed', param: 'reason' },
  interrupted_send_failed: { key: 'errors.interruptedSendFailed', param: 'error', nested: true },
  remote_relay_url_missing: { key: 'errors.remote.relayUrlMissing' },
  remote_relay_url_insecure: { key: 'errors.remote.relayUrlInsecure' },
  remote_auth_token_missing: { key: 'errors.remote.authTokenMissing' },
  remote_feature_off: { key: 'errors.remote.featureOff' },
  BUDGET_EXCEEDED: { key: 'errors.budgetExceeded' },
  calendar_auth: { key: 'errors.calendarAuth' },
  calendar_scope: { key: 'errors.calendarScope' },
  calendar_rate_limit: { key: 'errors.calendarRateLimit' },
  calendar_network: { key: 'errors.calendarNetwork' },
  calendar_failed: { key: 'errors.calendarFailed' },
  schedule_last_running: { key: 'errors.scheduleLastRunning' },
  schedule_last_check_failed: { key: 'errors.scheduleLastCheckFailed' },
  schedule_no_time_left: { key: 'errors.scheduleNoTimeLeft' },
  schedule_proposed_unsaved: { key: 'errors.scheduleProposedUnsaved' },
  schedule_not_proposed: { key: 'errors.scheduleNotProposed' },
  schedule_not_found: { key: 'errors.scheduleNotFound' },
  schedule_project_not_found: { key: 'errors.scheduleProjectNotFound' },
  schedule_firings_invalid_query: { key: 'errors.scheduleFiringsInvalidQuery' },
  schedule_catch_up_invalid: { key: 'errors.scheduleCatchUpInvalid', param: 'policy' },
  // A start error that came uncoded (`schedules::start_error`): its detail may hold an id or a path.
  schedule_start_failed: { key: 'errors.scheduleStartFailed' },
  // Why a run history row is `missed` (`schedules::catch_up`): a bare `message_code`.
  schedule_missed_too_late: { key: 'errors.scheduleMissedTooLate' },
  schedule_missed_skip: { key: 'errors.scheduleMissedSkip' },
  schedule_missed_caught_up: { key: 'errors.scheduleMissedCaughtUp' },
  schedule_missed_in_trash: { key: 'errors.scheduleMissedInTrash' },
  schedule_missed_feature_off: { key: 'errors.scheduleMissedFeatureOff' },
  // The detail lists the failed steps (`<step>: <error>; …`), too technical to show.
  remote_revoke_incomplete: { key: 'errors.remote.revokeIncomplete' },
}

// Engine ids an `engine` param quotes, as the UI names them (configHealth.ts does the
// same). Kept here, not imported: this file is in the phone Controller's graph.
// A Map, so an id such as `constructor` is not read off Object.prototype.
const ENGINE_NAMES: ReadonlyMap<string, string> = new Map([['claude', 'Claude'], ['codex', 'Codex']])

/** The UI-language message of a coded backend error, or `null` for any other error. */
export function backendErrorMessage(err: unknown, t: Translate): string | null {
  const match = String(err).match(/^(\w+): (.*)$/s)
  if (!match || !Object.prototype.hasOwnProperty.call(BACKEND_ERRORS, match[1])) return null
  const { key, param, nested } = BACKEND_ERRORS[match[1]]
  if (!param) return t(key)
  // First to last quote, so a name like `Bob's style` is kept whole.
  const value = match[2].match(/'(.*)'/s)?.[1] ?? ''
  if (nested) return t(key, { [param]: backendErrorText(value, t) })
  return t(key, { [param]: param === 'engine' ? (ENGINE_NAMES.get(value) ?? value) : value })
}

/** A start refused because its model is off (`model_disabled:<id>: …`, `run.errors.*`) in the UI language, else `null`. */
export function modelBlockedMessage(err: unknown, t: Translate): string | null {
  const blocked = modelBlockedError(err)
  if (!blocked) return null
  // Off in the project's own list (V3-64): the message names the project.
  const key = blocked.project === undefined ? blocked.code : `${blocked.code}Project`
  return t(`run.errors.${key}`, { model: blocked.model, project: blocked.project })
}

/** A feature refusal or `database_busy` ({@link featureErrorMessage}), else {@link modelBlockedMessage},
 * else {@link backendErrorMessage}, else the error as it came. */
export function backendErrorText(err: unknown, t: Translate): string {
  return featureErrorMessage(err, t) ?? modelBlockedMessage(err, t) ?? backendErrorMessage(err, t) ?? String(err)
}

/**
 * Command errors are `"<code>: <detail>"`; returns the code part, or null when
 * the message does not look like one (plain engine / IPC error).
 */
export function errorCode(e: unknown): { code: string | null; detail: string } {
  const msg = String(e instanceof Error ? e.message : e)
  const m = /^([a-z_]+):\s*(.*)$/s.exec(msg)
  return m ? { code: m[1], detail: m[2] } : { code: null, detail: msg }
}
