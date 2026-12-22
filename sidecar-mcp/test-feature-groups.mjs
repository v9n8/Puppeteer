#!/usr/bin/env node
// Feature switches on the built-in `puppeteer` MCP server: the groups listed in
// PUPPETEER_MCP_DISABLED_GROUPS (notes, slack, vps, aws, azure, schedules, dev_servers, code_index,
// session_history, github_inbox) are
// missing from tools/list and their tools answer tools/call as unknown; every
// other tool stays. `cloud_accounts_list` serves aws and azure: it goes once
// both are off and lists only the accounts of the one still on. `vps_run` ends
// ssh's options with `--`, so a username such as `-oProxyCommand=…` is never an option.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network.
//
// Usage: node sidecar-mcp/test-feature-groups.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { disabledGroups, dropGroups, hidden, keepEnabled, toolGroup } from './lib/feature-groups.mjs';
import { sshArgs } from './lib/ssh.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const SERVER = join(HERE, 'index.mjs');
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');
const PROJECT = 'proj-1';
const T0 = '2026-01-01T00:00:00Z';

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

// ---- Pure helpers ----------------------------------------------------------------

check([...disabledGroups(' notes, ,vps ')].join() === 'notes,vps', 'disabledGroups: trims and drops blanks');
check(disabledGroups(undefined).size === 0 && disabledGroups('').size === 0, 'disabledGroups: unset or empty hides nothing');
check(
  toolGroup('notes_list') === 'notes' && toolGroup('slack_threads_read') === 'slack' && toolGroup('vps_run') === 'vps' &&
    toolGroup('schedule_propose') === 'schedules' && toolGroup('dev_server_start') === 'dev_servers' &&
    toolGroup('code_index') === 'code_index',
  'toolGroup: prefixes map to groups',
);
check(
  ['sessions_recent', 'sessions_search', 'session_read'].every((n) => toolGroup(n) === 'session_history'),
  'toolGroup: the past-session read tools are session_history, by name',
);
check(
  toolGroup('session_flag_set') === null && toolGroup('session_archive') === null && toolGroup('skills_list') === null,
  'toolGroup: core tools (session flag / archive included) have no group',
);
const reg = dropGroups({ slack_threads_read: 1, notes_list: 2, git_status: 3 }, disabledGroups('slack,discord_threads,telegram_threads,bogus'));
check(Object.keys(reg).join() === 'notes_list,git_status', 'dropGroups: removes only the disabled groups');
check(
  !hidden('cloud_accounts_list', disabledGroups('aws')) && hidden('cloud_accounts_list', disabledGroups('azure,aws')),
  'hidden: cloud_accounts_list goes only once aws and azure are both off',
);
check(!hidden('git_accounts_list', disabledGroups('notes,slack,vps,aws,azure')), 'hidden: git_accounts_list is core');
const kept = keepEnabled({ aws: [1], azure: [2] }, disabledGroups('aws'));
check(kept.aws.length === 0 && kept.azure.length === 1, 'keepEnabled: empties the rows of a disabled group');
const argv = sshArgs(
  { host: 'example.com', port: 2222, username: '-oProxyCommand=touch /tmp/x', auth_method: 'key', private_key_path: '/k' },
  'uptime',
);
const dest = argv.indexOf('-oProxyCommand=touch /tmp/x@example.com');
check(dest > 0 && argv[dest - 1] === '--' && argv.indexOf('--') === dest - 1, 'vps_run: `--` sits right before the ssh destination');
check(argv.indexOf('-i') < dest - 1 && argv.indexOf('-p') < dest - 1 && argv.at(-1) === 'uptime', 'vps_run: options before `--`, command after the destination');

// ---- Fixture -------------------------------------------------------------------

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-feature-groups-'));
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

// ---- Drive the server -------------------------------------------------------------

// Sends `requests` ([method, params]) with ids 1..n; resolves to the replies by id.
function rpc(groups, requests) {
  return new Promise((resolve, reject) => {
    const env = { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: PROJECT };
    delete env.PUPPETEER_MCP_DISABLED_GROUPS;
    if (groups != null) env.PUPPETEER_MCP_DISABLED_GROUPS = groups;
    const child = spawn(process.execPath, [SERVER], { env, stdio: ['pipe', 'pipe', 'pipe'] });
    let out = '';
    child.stdout.on('data', (d) => (out += d));
    child.on('error', reject);
    child.on('close', () => {
      const byId = new Map();
      for (const line of out.split('\n').filter((l) => l.trim())) {
        const m = JSON.parse(line); // only JSON-RPC frames may reach stdout
        byId.set(m.id, m);
      }
      resolve(requests.map((_, i) => byId.get(i + 1)));
    });
    requests.forEach(([method, params], i) =>
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: i + 1, method, params })}\n`),
    );
    child.stdin.end();
  });
}

const names = (reply) => (reply?.result?.tools ?? []).map((t) => t.name);
const groupsIn = (list) => new Set(list.map(toolGroup).filter(Boolean));

// Unset: every group is there.
let [list] = await rpc(null, [['tools/list', {}]]);
const all = names(list);
check(['notes', 'slack', 'vps'].every((g) => groupsIn(all).has(g)), 'unset: all three groups listed');

// Notes off.
let [listed, add, info] = await rpc('notes', [
  ['tools/list', {}],
  ['tools/call', { name: 'notes_create', arguments: { content: 'hidden' } }],
  ['tools/call', { name: 'project_info', arguments: {} }],
]);
const withoutNotes = names(listed);
check(!withoutNotes.some((n) => n.startsWith('notes_')), 'notes off: no notes_* in tools/list');
check(withoutNotes.length === all.filter((n) => !n.startsWith('notes_')).length, 'notes off: every other tool still listed');
check(add?.error?.code === -32602 && add.error.message === 'Unknown tool: notes_create', 'notes off: notes_create is an unknown tool');
check(db.prepare('SELECT COUNT(*) AS n FROM notes').get().n === 0, 'notes off: nothing written');
check(/^# proj\n/.test(info?.result?.content?.[0]?.text ?? ''), 'notes off: project_info still works');

// Everything a switch can hide is off: only core tools stay.
[listed, add] = await rpc('notes,slack,discord_threads,telegram_threads,vps,schedules,dev_servers,code_index,session_history,github_inbox', [
  ['tools/list', {}],
  ['tools/call', { name: 'vps_list', arguments: {} }],
]);
const core = names(listed);
check(groupsIn(core).size === 0, 'all off: no notes / slack / vps / schedule / dev server / code index / session history / github inbox tool listed');
check(!['pr_inbox_list', 'pr_review_history', 'mentions_list'].some((n) => core.includes(n)), 'all off: the github inbox tools are not listed');
check(['session_flag_set', 'project_info', 'skills_list', 'rules_list'].every((n) => core.includes(n)), 'all off: core tools stay');
check(add?.error?.message === 'Unknown tool: vps_list', 'all off: vps_list is an unknown tool');

// Session history off: the read tools go, flag / archive stay.
let read;
[listed, read] = await rpc('session_history', [
  ['tools/list', {}],
  ['tools/call', { name: 'session_read', arguments: { run_id: 'nope' } }],
]);
const noHistory = names(listed);
check(
  !['sessions_recent', 'sessions_search', 'session_read'].some((n) => noHistory.includes(n)),
  'session_history off: sessions_recent / sessions_search / session_read not listed',
);
check(
  ['session_flag_set', 'session_archive', 'project_info'].every((n) => noHistory.includes(n)) &&
    noHistory.length === all.length - 3,
  'session_history off: flag / archive and every other tool still listed',
);
check(read?.error?.message === 'Unknown tool: session_read', 'session_history off: session_read is an unknown tool');

// Cloud accounts: one provider off leaves the tool with the other's accounts.
const cloudText = (reply) => reply?.result?.content?.[0]?.text ?? '';
let cloud;
[listed, cloud] = await rpc(null, [['tools/list', {}], ['tools/call', { name: 'cloud_accounts_list', arguments: {} }]]);
check(/aws-prod/.test(cloudText(cloud)) && /az-staging/.test(cloudText(cloud)), 'cloud: both providers listed while on');
[listed, cloud] = await rpc('aws', [['tools/list', {}], ['tools/call', { name: 'cloud_accounts_list', arguments: {} }]]);
check(names(listed).includes('cloud_accounts_list'), 'aws off: cloud_accounts_list still listed');
check(!/aws-prod/.test(cloudText(cloud)) && /az-staging/.test(cloudText(cloud)), 'aws off: only Azure accounts listed');
[listed, cloud] = await rpc('notes,slack,vps,aws,azure', [
  ['tools/list', {}],
  ['tools/call', { name: 'cloud_accounts_list', arguments: {} }],
]);
check(!names(listed).includes('cloud_accounts_list'), 'aws + azure off: cloud_accounts_list not listed');
check(cloud?.error?.message === 'Unknown tool: cloud_accounts_list', 'aws + azure off: cloud_accounts_list is an unknown tool');
check(names(listed).includes('git_accounts_list'), 'all off: git_accounts_list stays (code hosting is core)');

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
