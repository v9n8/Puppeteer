// Tool groups of the built-in `puppeteer` server that a feature switch can hide.
// The app lists the groups to hide in env PUPPETEER_MCP_DISABLED_GROUPS: switched off,
// or not allowed in the run's permission mode (`builtin_gates` in
// src-tauri/src/commands/mcp_tool_groups.rs). A hidden tool is left out
// of tools/list and answers tools/call as an unknown tool.

const PREFIXES = { notes: 'notes_', slack: 'slack_threads_', vps: 'vps_', schedules: 'schedule_', dev_servers: 'dev_server_', code_index: 'code_index' };
// Groups matched by exact name: `session_flag_set` / `session_archive` share the
// prefix but tidy other sessions; they are not past-session reading.
const NAMED = {
  session_history: ['sessions_recent', 'sessions_search', 'session_read'],
  github_inbox: ['pr_inbox_list', 'pr_review_history', 'mentions_list'],
};
// A tool serving several groups: hidden only once all of them are off.
// `git_accounts_list` has no group: code hosting is core.
const SHARED = { cloud_accounts_list: ['aws', 'azure'] };
// `slack_threads_*` serve every thread source, one group per source: hidden only
// once every source is off, and they leave out the rows of the sources that are off.
export const THREAD_SOURCE_GROUPS = { slack: 'slack', discord: 'discord_threads', telegram: 'telegram_threads' };

/** `"notes, vps"` → Set {notes, vps}. Unknown names are kept but match nothing. */
export function disabledGroups(value) {
  return new Set(String(value ?? '').split(',').map((g) => g.trim()).filter(Boolean));
}

/** The group a tool belongs to, or null for tools no switch can hide. */
export function toolGroup(name) {
  return (
    Object.keys(NAMED).find((g) => NAMED[g].includes(name)) ??
    Object.keys(PREFIXES).find((g) => name.startsWith(PREFIXES[g])) ??
    null
  );
}

/** Whether `disabled` hides the tool `name`. */
export function hidden(name, disabled) {
  const group = toolGroup(name);
  const shared = SHARED[name] ?? (group === 'slack' ? Object.values(THREAD_SOURCE_GROUPS) : null);
  return shared ? shared.every((g) => disabled.has(g)) : disabled.has(group);
}

/** The thread sources (`slack`, `discord`, `telegram`) whose group `disabled` leaves on. */
export function sourcesOn(disabled) {
  return Object.entries(THREAD_SOURCE_GROUPS)
    .filter(([, g]) => !disabled.has(g))
    .map(([source]) => source);
}

/** Remove the tools of `disabled` groups from the registry, in place. */
export function dropGroups(tools, disabled) {
  for (const name of Object.keys(tools)) {
    if (hidden(name, disabled)) delete tools[name];
  }
  return tools;
}

/** `{ aws: [...], azure: [...] }` with the rows of a disabled group emptied. */
export function keepEnabled(byGroup, disabled) {
  return Object.fromEntries(Object.entries(byGroup).map(([g, rows]) => [g, disabled.has(g) ? [] : rows]));
}
