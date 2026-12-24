// Fixture Puppeteer backend: answers the app commands a run view makes, from
// in-memory synthetic rows. It stands in for the Rust host (commands only); the
// app's stores, shims and components that call it are the real ones.
import { ACCT_A, ACCT_B, CATALOG, PROJECT, toNdjson } from './events.mjs'

const T0 = '2026-12-15T00:00:00Z'

export function codexRun(id, fields = {}) {
  return {
    id, project_id: PROJECT, repo_id: null, run_type: 'session', ref_number: null, status: 'done', engine: 'codex',
    model: null, input_path: null, output_path: null, session_id: null, claude_account_id: null,
    codex_account_id: null, started_at: T0, finished_at: null, created_at: T0, last_activity_at: T0,
    title: `Fixture ${id}`, pinned: false, protected: false, role: null, ...fields,
  }
}

const account = (id, isDefault) => ({
  id, label: `Account ${id.slice(-1).toUpperCase()}`, home_dir: `/fixture/home/${id}`, email: null,
  auth_method: 'chatgpt', status: 'ok', is_default: isDefault, last_checked_at: T0, created_at: T0,
})

const cacheEntry = (key, models) => ({
  account_key: key, account_label: `Account ${key.slice(-1).toUpperCase()}`, source: 'codex', refreshed_at: T0,
  models, error: null, lifetime: `life-${key}`, reported_default: null, scanning: null,
})

/** Commands that read or refresh the model catalog or start model work: opening or reopening the meter must issue none of these. */
export const MODEL_WORK = /model|catalog|refresh_codex|discover_claude|validate_claude|start_run|resume_run|send_user_message|steer_run/

export function createBackend({ runs, logs = {}, settings = {} }) {
  const state = {
    runs,
    logs, // runId -> event objects, oldest first
    settings: {
      default_engine: 'codex', language: 'en', theme: 'light', context_warn_percent: '80',
      context_limit_override: '', enabled_models: '', default_permission_mode: 'default', ...settings,
    },
    /** Pending resume promises, so a test can hold a send open. */
    holdResume: null,
  }
  const project = {
    id: PROJECT, name: 'Fixture project', path: '/fixture/proj', github_owner: null, github_repo: null, created_at: T0,
    github_account_id: null, github_account_ids: [], gitlab_account_id: null, gitlab_account_ids: [],
    aws_account_id: null, aws_account_ids: [], azure_account_id: null, azure_account_ids: [],
    claude_account_id: null, codex_account_id: null, run_count: runs.length, last_used_at: T0, position: 0,
    color: null, icon: null, hidden: false, session_defaults: null,
  }
  const page = (runId) => {
    const records = toNdjson(state.logs[runId] ?? [])
    const size = records.reduce((n, r) => n + Buffer.byteLength(r) + 1, 0)
    return {
      records, cursor: 0, has_more: false, preamble: null,
      revision: { source: 'conventional', path: null, size, mtime_ns: size, transcript_size: null, transcript_mtime_ns: null },
    }
  }

  function handle(cmd, args) {
    switch (cmd) {
      case 'get_settings': return { ...state.settings }
      case 'update_setting': state.settings[args.key] = args.value; return null
      case 'get_model_caches': return {
        claude: {}, codex: { [ACCT_A]: cacheEntry(ACCT_A, CATALOG[ACCT_A]), [ACCT_B]: cacheEntry(ACCT_B, CATALOG[ACCT_B]) },
        claude_active_key: 'default', codex_active_key: ACCT_A, claude_validation: {}, claude_validation_active_key: '',
      }
      case 'list_projects': return [project]
      case 'list_runs': return state.runs.map((r) => ({ ...r }))
      case 'list_codex_accounts': return [account(ACCT_A, true), account(ACCT_B, false)]
      case 'get_run_log_page': return page(args.runId)
      case 'get_run_log_revision': return page(args.runId).revision
      case 'get_run_log': return { content: toNdjson(state.logs[args.runId] ?? []).join('\n') }
      case 'get_run_tool_records': case 'get_run_edit_records': case 'get_run_user_records':
      case 'get_run_subagent_records': return { records: [], truncated: [] }
      case 'resume_run': return state.holdResume ? state.holdResume : null
      case 'plugin:window|get_all_windows': return []
      case 'list_live_runs': return state.runs.filter((r) => r.status === 'running').map((r) => r.id)
      // The composer reads the PR lists, gated by a feature: every feature off.
      case 'get_features': return []
      // The session composer reads the side chats it may reference: none.
      case 'side_chat_refs': return []
      default:
        // Every other read of a run view (accounts of other services, flags,
        // servers, bookmarks...) is unrelated to the meter: empty.
        return cmd.startsWith('list_') ? [] : null
    }
  }
  return { state, handle }
}
