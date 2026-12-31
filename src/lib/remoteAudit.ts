// Turns a remote-control audit row (`action` / `result` / `reason` codes written by
// src-tauri/src/remote) into i18n keys for the Activity log, plus the group its
// filter chip uses. Only ids live here; the text is in `remote.activity.*`.
// A code this file does not know is returned raw, so a new backend action still
// shows up instead of vanishing.

export type AuditGroup = 'login' | 'command' | 'permission' | 'config'
export const AUDIT_GROUPS: readonly AuditGroup[] = ['login', 'command', 'permission', 'config']

/** Owner / sign-in actions that read as a whole sentence per result. */
export const SENTENCE_ACTIONS: readonly string[] = [
  'authenticate',
  'login',
  'create_session_link',
  'end_session',
  'set_master_password',
  'clear_master_password',
  'kick_controller',
  'revoke_all',
  'clear_auth_token',
]

/** Phone commands (the host's allow-list) plus `unknown`, an unreadable command. */
export const COMMAND_ACTIONS: readonly string[] = [
  'respond_permission',
  'start_run',
  'request_history',
  'cancel_run',
  'send_chat_message',
  'set_run_meta',
  'list_runs',
  'list_projects',
  'list_slash_commands',
  'list_engine_models',
  'list_project_files',
  'list_plan_usage',
  'open_run',
  'close_run',
  'mark_run_read',
  'list_pending',
  'save_pasted_text',
  'note_list',
  'note_search',
  'note_add',
  'note_update',
  'note_delete',
  'note_get',
  'project_toggles_get',
  'project_toggle_set',
  'push_config',
  'push_visibility',
  'push_subscribe',
  'push_unsubscribe',
  'push_test',
  'unknown',
]

/** Reasons with a translated text. Free-form details (`bytes=…`) stay raw. */
export const KNOWN_REASONS: readonly string[] = [
  'action_not_allowed',
  'bad_decision',
  'duplicate_request',
  'rate_limited',
  'malformed',
  'wrong_run',
  'not_found',
  'remember_not_allowed',
  'too_large',
  'permission_mode_not_allowed',
  'in_flight',
  'mirrored_fork_required',
  'session_selection',
  'account_rejected',
  'bad_otp',
  'bad_password',
  'legacy_salt',
  'throttled',
  'outdated_controller',
  'allow_always',
  'deny_always',
  'bad_mime',
  'too_many',
  'too_many_images',
  'send_failed',
  'host_failed',
  'delete_stored_session',
  // Revoke all's steps; a failed Revoke all lists every failed one, comma-joined.
  'end_session',
  'clear_master_password',
]

const LOGIN = new Set(['authenticate', 'login', 'kick_controller', 'end_session'])
const CONFIG = new Set(['create_session_link', 'set_master_password', 'clear_master_password', 'revoke_all', 'clear_auth_token'])
const PREFIX = 'remote.activity'

export function auditGroup(action: string): AuditGroup {
  if (LOGIN.has(action)) return 'login'
  if (CONFIG.has(action)) return 'config'
  if (action === 'respond_permission') return 'permission'
  return 'command'
}

export interface AuditLine {
  group: AuditGroup
  tone: 'success' | 'error' | 'neutral'
  /** i18n key of the sentence, or null with the raw action in `text`. */
  textKey: string | null
  text: string | null
  /** Result chip for command rows; a sentence row already says how it went. */
  resultKey: string | null
  /** Raw result when it is neither accepted nor rejected. */
  result: string | null
  /** i18n keys of the reason (one per step of a comma-joined list), or empty with the raw reason;
   * empty and null when none. */
  reasonKeys: string[]
  reason: string | null
}

/** Sentences that already name the reason, so it is not repeated beside them. */
function specialSentence(action: string, result: string, reason: string | null): string | null {
  if (result !== 'rejected') return null
  if (action === 'authenticate' && reason === 'bad_otp') return `${PREFIX}.event.authenticate.badCode`
  if (action === 'login' && reason === 'bad_password') return `${PREFIX}.event.login.badPassword`
  return null
}

export function auditLine(e: { action: string; result: string; reason: string | null }): AuditLine {
  const known = e.result === 'accepted' || e.result === 'rejected'
  const tone = e.result === 'accepted' ? 'success' : e.result === 'rejected' ? 'error' : 'neutral'
  const line: AuditLine = {
    group: auditGroup(e.action),
    tone,
    textKey: null,
    text: null,
    resultKey: known ? `${PREFIX}.result.${e.result}` : null,
    result: known ? null : e.result,
    reasonKeys: [],
    reason: null,
  }
  const special = specialSentence(e.action, e.result, e.reason)
  if (special) return { ...line, textKey: special, resultKey: null }
  if (known && SENTENCE_ACTIONS.includes(e.action)) {
    line.textKey = `${PREFIX}.event.${e.action}.${e.result}`
    line.resultKey = null
  } else if (COMMAND_ACTIONS.includes(e.action)) {
    line.textKey = `${PREFIX}.command.${e.action}`
  } else {
    line.text = e.action
  }
  if (e.reason) {
    // Split only when every part is known: a free-form detail stays whole and raw.
    const steps = e.reason.split(', ')
    if (steps.every((s) => KNOWN_REASONS.includes(s))) line.reasonKeys = steps.map((s) => `${PREFIX}.reason.${s}`)
    else line.reason = e.reason
  }
  return line
}

/** Rows of one group (all rows for `null`), order kept. */
export function filterAudit<T extends { action: string }>(rows: readonly T[], group: AuditGroup | null): T[] {
  return group ? rows.filter((r) => auditGroup(r.action) === group) : [...rows]
}
