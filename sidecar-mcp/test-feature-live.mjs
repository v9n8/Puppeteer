#!/usr/bin/env node
// A feature switched off in Settings → Features after the built-in `puppeteer`
// server started: its tools answer tools/call with an error result, within the
// 2 s settings cache, and work again once the switch is back on. Groups hidden at
// start stay unknown tools, tools/list never changes, and the server only reads
// the settings. The sidecar's group → feature map must match the Rust table.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network.
//
// Usage: node sidecar-mcp/test-feature-live.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { setTimeout as sleep } from 'node:timers/promises';
import { GROUP_FEATURES, LOCKED_MODULES, TTL_MS, liveGate, offGroups, refusal } from './lib/feature-live.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const SERVER = join(HERE, 'index.mjs');
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');
const RUST = join(HERE, '..', 'src-tauri', 'src');
const PROJECT = 'proj-1';
const T0 = '2026-01-01T00:00:00Z';
const OFF_TEXT = 'turned off in Settings → Features';
// Past the cache window with room for a slow CI machine.
const WAIT_MS = TTL_MS + 500;

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

// ---- Drift against the Rust tables --------------------------------------------------

const mcpRs = readFileSync(join(RUST, 'commands', 'mcp_tool_groups.rs'), 'utf8');
const block = mcpRs.match(/const PUPPETEER_TOOL_GROUPS[\s\S]*?\n\];/)?.[0] ?? '';
const rustGroups = Object.fromEntries([...block.matchAll(/\("(\w+)",\s*"([\w.]+)"\)/g)].map((m) => [m[1], m[2]]));
check(
  Object.keys(rustGroups).length > 0 && JSON.stringify(rustGroups) === JSON.stringify(GROUP_FEATURES),
  'drift: GROUP_FEATURES equals PUPPETEER_TOOL_GROUPS in mcp_tool_groups.rs',
);
const modRs = readFileSync(join(RUST, 'features', 'mod.rs'), 'utf8');
const lockedInRust = new Map([...modRs.matchAll(/Module \{\s*id: "(\w+)",[\s\S]*?locked: (true|false)/g)].map((m) => [m[1], m[2] === 'true']));
const usedModules = [...new Set(Object.values(GROUP_FEATURES).map((f) => f.split('.')[0]))];
check(
  usedModules.every((m) => lockedInRust.has(m) && lockedInRust.get(m) === LOCKED_MODULES.has(m)),
  'drift: LOCKED_MODULES matches the locked modules in features/mod.rs',
);

// ---- Pure helpers ----------------------------------------------------------------

const rows = (o) => new Map(Object.entries(o));
check([...offGroups(rows({ 'feature.infra_access.vps': 'false' }))].join() === 'vps', 'offGroups: prop "false" → off');
check(offGroups(rows({ 'feature.productivity.notes': ' false ' })).has('notes'), 'offGroups: value is trimmed');
check(
  [...offGroups(rows({ 'feature.infra_access': 'false' }))].sort().join() === 'aws,azure,vps',
  'offGroups: an unlocked module "false" turns off all its groups',
);
check(
  offGroups(rows({ 'feature.library': 'false', 'feature.sessions': 'false' })).size === 0,
  'offGroups: the row of a locked module (library / sessions) is ignored',
);
check(offGroups(rows({ 'feature.library.code_index': 'false' })).has('code_index'), 'offGroups: a locked module\'s prop row still counts');
check(
  offGroups(rows({ 'feature.infra_access.vps': 'true', 'feature.productivity.notes': '0', 'feature.integrations': 'off' })).size === 0 &&
    offGroups(new Map()).size === 0,
  'offGroups: "true", other values and missing rows add nothing',
);

const none = new Set();
check(
  refusal('vps_list', none, new Set(['vps']))?.includes(OFF_TEXT) && refusal('vps_list', none, none) === null,
  'refusal: a tool of a live-off group is refused',
);
check(
  refusal('cloud_accounts_list', none, new Set(['aws'])) === null &&
    refusal('cloud_accounts_list', new Set(['azure']), new Set(['aws'])) !== null,
  'refusal: cloud_accounts_list only once aws and azure are both off (start ∪ live)',
);
const everything = new Set(Object.keys(GROUP_FEATURES));
check(
  refusal('git_accounts_list', everything, everything) === null && refusal('project_info', everything, everything) === null,
  'refusal: tools of no group are never refused',
);

// liveGate with a fake clock and reader: no real waiting.
let clock = 1000;
let reads = 0;
let reader = () => rows({ 'feature.infra_access.vps': 'false' });
const logs = [];
let gate = liveGate({ read: () => (reads++, reader()), now: () => clock, log: (m) => logs.push(m) });
for (let i = 0; i < 5; i++) {
  gate();
  clock += 300;
}
check(reads === 1 && gate().has('vps'), 'liveGate: one read per window, however many calls');
clock = 1000 + TTL_MS + 1;
gate();
check(reads === 2, 'liveGate: reads again once the window has passed');
reader = () => {
  throw new Error('database is locked');
};
clock += TTL_MS;
const keptOff = gate().has('vps');
clock += TTL_MS;
check(keptOff && gate().has('vps') && reads === 4, 'liveGate: a failed read keeps the last good state');
check(logs.length === 1 && /database is locked/.test(logs[0]), 'liveGate: a failure streak is logged once');
reader = () => new Map();
clock += TTL_MS;
check(gate().size === 0, 'liveGate: a good read after failures replaces the state');
reader = () => {
  throw new Error('again');
};
clock += TTL_MS;
gate();
check(logs.length === 2, 'liveGate: a new failure after a success is logged again');
logs.length = 0;
gate = liveGate({ read: () => reader(), now: () => clock, log: (m) => logs.push(m) });
check(gate().size === 0 && logs.length === 1, 'liveGate: failing first read → nothing off (start state), logged once');

// ---- Fixture -------------------------------------------------------------------

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-feature-live-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.prepare("INSERT INTO projects (id, name, path, created_at) VALUES (?, 'proj', '/tmp/proj-1', ?)").run(PROJECT, T0);
db.prepare("INSERT INTO aws_accounts (id, label, auth_method, region, created_at) VALUES ('aws-1', 'aws-prod', 'profile', 'ap-northeast-1', ?)").run(T0);
db.prepare("INSERT INTO azure_accounts (id, label, created_at) VALUES ('az-1', 'az-staging', ?)").run(T0);
db.prepare("INSERT INTO project_aws_accounts (project_id, account_id, created_at) VALUES (?, 'aws-1', ?)").run(PROJECT, T0);
db.prepare("INSERT INTO project_azure_accounts (project_id, account_id, created_at) VALUES (?, 'az-1', ?)").run(PROJECT, T0);

/** Replace every `feature.*` row with `o`. */
function setFeatures(o) {
  db.exec("DELETE FROM settings WHERE key LIKE 'feature.%'");
  const put = db.prepare('INSERT INTO settings (key, value) VALUES (?, ?)');
  for (const [k, v] of Object.entries(o)) put.run(k, v);
}
const settingsDump = () => JSON.stringify(db.prepare('SELECT key, value FROM settings ORDER BY key').all());

// ---- Drive the server -------------------------------------------------------------

/** A server child kept open; `call(method, params)` resolves to the reply with that id. */
function startServer(groups) {
  const env = { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: PROJECT };
  delete env.PUPPETEER_MCP_DISABLED_GROUPS;
  if (groups != null) env.PUPPETEER_MCP_DISABLED_GROUPS = groups;
  const child = spawn(process.execPath, [SERVER], { env, stdio: ['pipe', 'pipe', 'pipe'] });
  const pending = new Map();
  let nextId = 1;
  let buf = '';
  child.stdout.on('data', (d) => {
    buf += d;
    let nl;
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl);
      buf = buf.slice(nl + 1);
      if (!line.trim()) continue;
      const m = JSON.parse(line); // only JSON-RPC frames may reach stdout
      pending.get(m.id)?.(m);
      pending.delete(m.id);
    }
  });
  const exited = new Promise((resolve) => child.on('close', resolve));
  return {
    call(method, params) {
      const id = nextId++;
      return new Promise((resolve) => {
        pending.set(id, resolve);
        child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
      });
    },
    close() {
      child.stdin.end();
      return exited;
    },
  };
}

/** One fresh server: send `requests` ([method, params]) in order, collect the replies. */
async function rpc(groups, requests) {
  const s = startServer(groups);
  const out = await Promise.all(requests.map(([method, params]) => s.call(method, params)));
  await s.close();
  return out;
}

const tool = (name, args = {}) => ['tools/call', { name, arguments: args }];
const text = (reply) => reply?.result?.content?.[0]?.text ?? '';
const refused = (reply) => reply?.result?.isError === true && text(reply).includes(OFF_TEXT);
const names = (reply) => (reply?.result?.tools ?? []).map((t) => t.name);

// A representative tool per group (cloud_accounts_list covers aws + azure together).
const PER_GROUP = {
  notes: 'notes_list',
  slack: 'slack_threads_list',
  vps: 'vps_list',
  schedules: 'schedule_propose',
  dev_servers: 'dev_server_list',
  code_index: 'code_index',
  session_history: 'sessions_recent',
  github_inbox: 'pr_inbox_list',
};

setFeatures({});
const [baseList] = await rpc(null, [['tools/list', {}]]);

// Every group's prop row off in a fresh process.
setFeatures(Object.fromEntries(Object.values(GROUP_FEATURES).map((f) => [`feature.${f}`, 'false'])));
let before = settingsDump();
const perGroup = Object.entries(PER_GROUP);
const replies = await rpc(null, [
  ['tools/list', {}],
  ...perGroup.map(([, name]) => tool(name)),
  tool('cloud_accounts_list'),
  tool('project_info'),
  tool('git_accounts_list'),
]);
const [listed, ...calls] = replies;
perGroup.forEach(([group, name], i) => check(refused(calls[i]), `prop off: ${name} (${group}) is refused`));
const [cloud, info, git] = calls.slice(perGroup.length);
check(refused(cloud), 'prop off: cloud_accounts_list is refused once aws and azure are both off');
check(/^# proj\n/.test(text(info)) && !info.result.isError, 'all off: project_info still works');
check(!git?.result?.isError && !text(git).includes(OFF_TEXT), 'all off: git_accounts_list still works');
check(
  names(listed).length > 0 && JSON.stringify(names(listed)) === JSON.stringify(names(baseList)),
  'all off: tools/list is the same as at start',
);
check(settingsDump() === before, 'read-only: the server leaves the settings rows as they were');

// Module rows: an unlocked module turns its groups off; a locked one is ignored.
setFeatures({ 'feature.infra_access': 'false', 'feature.library': 'false', 'feature.sessions': 'false' });
const [vpsMod, codeIdx, recent] = await rpc(null, [tool('vps_list'), tool('code_index'), tool('sessions_recent')]);
check(refused(vpsMod), 'module off: vps_list is refused when infra_access is off');
check(!refused(codeIdx), 'locked module: library off does not refuse code_index');
check(!refused(recent), 'locked module: sessions off does not refuse sessions_recent');

// Only AWS off: the shared tool works and lists only Azure accounts.
setFeatures({ 'feature.infra_access.aws': 'false' });
const [awsOff] = await rpc(null, [tool('cloud_accounts_list')]);
check(!awsOff?.result?.isError && /az-staging/.test(text(awsOff)) && !/aws-prod/.test(text(awsOff)), 'aws off: cloud_accounts_list lists only Azure accounts');

// A running server picks the switch up within the cache window, both ways.
setFeatures({});
const s = startServer(null);
check(!refused(await s.call(...tool('vps_list'))), 'running: vps_list works while on');
setFeatures({ 'feature.infra_access.vps': 'false' });
await sleep(WAIT_MS);
check(refused(await s.call(...tool('vps_list'))), 'running: vps_list refused after it is switched off, no restart');
setFeatures({ 'feature.infra_access.vps': 'true' });
await sleep(WAIT_MS);
check(!refused(await s.call(...tool('vps_list'))), 'running: vps_list works again once switched back on');
setFeatures({ 'feature.infra_access.vps': 'false' });
await sleep(WAIT_MS);
check(refused(await s.call(...tool('vps_list'))), 'running: vps_list refused again when switched off again');
setFeatures({});
await sleep(WAIT_MS);
check(!refused(await s.call(...tool('vps_list'))), 'running: vps_list works again once the row is deleted');
await s.close();

// Switching on never lifts a start-time hide (switched off, or plan mode).
setFeatures({ 'feature.infra_access.vps': 'true', 'feature.orchestration.dev_servers': 'true' });
const [vpsHidden] = await rpc('vps', [tool('vps_list')]);
check(vpsHidden?.error?.message === 'Unknown tool: vps_list', 'start-hidden: vps_list stays an unknown tool with its row "true"');
const [devHidden] = await rpc('dev_servers', [tool('dev_server_list')]);
check(devHidden?.error?.message === 'Unknown tool: dev_server_list', 'plan mode: dev_server_list stays an unknown tool');

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
