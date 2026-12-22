// Which tools of the built-in `puppeteer` server only read, and which change something.
// Read = changes no data, sends nothing of the agent's outside the machine and runs no
// command for the agent (fixed local read-only helpers such as `git status` / `git ls-files`
// / `lsof` are fine). A read tool may read from the network: pr_inbox_list / mentions_list
// can make the app run its own GitHub round (GETs with fixed queries, the poller's). In
// doubt: write. Codex runs the read tools without asking in every permission
// mode (sidecar-codex/mcp-tool-approvals.mjs); write tools keep the mode's approval.
// test-tool-access.mjs fails when a tool in tools/list is in neither set.

export const READ_TOOLS = new Set([
  'notes_list', 'notes_read', 'notes_search',
  'slack_threads_list', 'slack_threads_read', 'slack_threads_search',
  'sessions_recent', 'sessions_search', 'session_read',
  'project_info', 'projects_list', 'repos_list', 'file_tree', 'git_status', 'git_diff',
  'git_accounts_list', 'cloud_accounts_list', 'vps_list',
  'code_index',
  // The app's PR Inbox / Mentions lists; may trigger the app's GitHub round (see above).
  'pr_inbox_list', 'pr_review_history', 'mentions_list',
  'dev_server_list', 'dev_server_logs',
  'skills_list', 'skills_read', 'skills_list_files', 'skills_read_file', 'rules_list', 'rules_read',
]);

export const WRITE_TOOLS = new Set([
  'notes_create', 'notes_update', 'notes_append', 'notes_delete', 'notes_set_project', 'notes_reorder',
  'slack_threads_rename', 'slack_threads_delete', 'slack_threads_set_project',
  // They update another session's row.
  'session_flag_set', 'session_archive',
  'projects_create', 'repos_add', 'repos_remove',
  // An ssh command on a managed server.
  'vps_run',
  // They create a proposal in the app.
  'schedule_propose', 'mcp_server_propose',
  // dev_server_start creates the server's log file.
  'dev_server_start', 'dev_server_stop',
  'skills_create', 'skills_update', 'skills_delete', 'skills_write_file', 'skills_delete_file',
  'rules_create', 'rules_update', 'rules_delete',
]);

/** Names in neither set: a tool nobody has classified yet. */
export function unclassified(names) {
  return names.filter((n) => !READ_TOOLS.has(n) && !WRITE_TOOLS.has(n));
}

/** Set entries that are not in `names` (the server's full tools/list): a removed or renamed tool. */
export function stale(names) {
  const listed = new Set(names);
  return [...READ_TOOLS, ...WRITE_TOOLS].filter((n) => !listed.has(n));
}

// Codex 0.179.0 refuses a write tool itself under `approval_policy = never` and drops any
// reason a client sends, so this is how the agent learns what to tell the user.
export const CODEX_WRITE_NOTE =
  'Puppeteer tools that change data need the user\'s approval. Auto and Plan modes do not ask, so Codex declines them ("MCP tool call requires approval, but approval policy is never"). When that happens, do not retry: tell the user that the current mode (Auto or Plan) cannot approve this tool and ask them to switch the session to Ask or Bypass permissions. Read-only Puppeteer tools run in every mode.';

/** Extra `initialize` result fields: the note above, for Codex's MCP client only (Claude is unchanged). */
export function serverInstructions(clientInfo) {
  return clientInfo?.name === 'codex-mcp-client' ? { instructions: CODEX_WRITE_NOTE } : {};
}
