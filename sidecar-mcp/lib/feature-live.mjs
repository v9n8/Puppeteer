// Feature switches seen by a running `puppeteer` server. The groups in
// PUPPETEER_MCP_DISABLED_GROUPS are fixed at start (lib/feature-groups.mjs); a
// feature switched off in Settings → Features afterwards is read from the app's
// `settings` table and its tools are refused at call time, without a restart.
// Only explicit `"false"` rows count: a missing row leaves the start state, so
// switching a feature back on never makes a start-hidden tool callable.

import { hidden } from './feature-groups.mjs';

// Mirror of PUPPETEER_TOOL_GROUPS in src-tauri/src/commands/mcp_tool_groups.rs
// (test-feature-live.mjs asserts they are equal). `discord` / `telegram` are opt-in:
// with no row they stay as the start state set them.
export const GROUP_FEATURES = {
  notes: 'productivity.notes',
  slack: 'integrations.slack',
  discord_threads: 'integrations.discord',
  telegram_threads: 'integrations.telegram',
  vps: 'infra_access.vps',
  aws: 'infra_access.aws',
  azure: 'infra_access.azure',
  schedules: 'orchestration.schedules',
  dev_servers: 'orchestration.dev_servers',
  code_index: 'library.code_index',
  session_history: 'sessions.cross_session_search',
  github_inbox: 'code_hosting.pr_inbox',
};
// A locked module ignores its own row (`resolve` in src-tauri/src/features/mod.rs);
// asserted against mod.rs by the test.
export const LOCKED_MODULES = new Set(['sessions', 'library']);
export const TTL_MS = 2000;

const isOff = (value) => typeof value === 'string' && value.trim() === 'false';

/** Map of `feature.*` rows (key → value) → Set of groups explicitly switched off. */
export function offGroups(rows) {
  const off = new Set();
  for (const [group, feature] of Object.entries(GROUP_FEATURES)) {
    const module = feature.split('.')[0];
    const moduleOff = !LOCKED_MODULES.has(module) && isOff(rows.get(`feature.${module}`));
    if (moduleOff || isOff(rows.get(`feature.${feature}`))) off.add(group);
  }
  return off;
}

/**
 * `() => Set` of groups switched off now, re-read at most once per TTL_MS. A failed
 * read keeps the last good Set (empty before any: the start state stands) and is
 * logged once until a read succeeds again, so a busy DB never fails a tool call.
 */
export function liveGate({ read, now = Date.now, log = () => {} }) {
  let off = new Set();
  let readAt = -Infinity;
  let failing = false;
  return () => {
    const t = now();
    if (t - readAt < TTL_MS) return off;
    readAt = t;
    try {
      off = offGroups(read());
      failing = false;
    } catch (e) {
      if (!failing) log(`feature switches: settings read failed, keeping the last known state: ${e && e.message ? e.message : e}`);
      failing = true;
    }
    return off;
  };
}

/** Error text for a tool hidden by the start groups or the live ones, else null. */
export function refusal(name, start, live) {
  return hidden(name, new Set([...start, ...live])) ? `${name} is turned off in Settings → Features.` : null;
}

/** The `feature.*` rows of the app's settings, over the sidecar's shared handle. Read-only. */
export function readFeatureRows(db) {
  const rows = db().prepare("SELECT key, value FROM settings WHERE key LIKE 'feature.%'").all();
  return new Map(rows.map((r) => [r.key, r.value]));
}
