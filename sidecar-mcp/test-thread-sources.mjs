#!/usr/bin/env node
// Thread sources on the `slack_threads_*` tools (DV-91, Discord rows DV-94): each thread carries its
// `source`; the tools serve the Slack, Discord and Telegram groups and go only once
// all three are off; rows of a source that is off (at start or switched off live)
// are neither returned nor changed, whatever `sources` argument the model sends;
// no source on means no row; the read tools say thread text is data.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs` over
// stdio. No network.
//
// Usage: node sidecar-mcp/test-thread-sources.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { disabledGroups, hidden, sourcesOn, THREAD_SOURCE_GROUPS } from './lib/feature-groups.mjs';
import { GROUP_FEATURES, offGroups, refusal } from './lib/feature-live.mjs';
import { DATA_NOT_INSTRUCTIONS } from './lib/slack-thread-tools.mjs';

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

// ---- Pure rules -------------------------------------------------------------------

check(
  JSON.stringify(THREAD_SOURCE_GROUPS) === '{"slack":"slack","discord":"discord_threads","telegram":"telegram_threads"}',
  'groups: one per thread source',
);
check(
  !hidden('slack_threads_list', disabledGroups('slack')) && !hidden('slack_threads_read', disabledGroups('slack,discord_threads')),
  'hidden: thread tools stay while one source is on',
);
check(hidden('slack_threads_list', disabledGroups('slack,discord_threads,telegram_threads')), 'hidden: thread tools go once all three are off');
check(sourcesOn(disabledGroups('slack,discord_threads')).join() === 'telegram', 'sourcesOn: the sources left on');
check(sourcesOn(new Set()).join() === 'slack,discord,telegram', 'sourcesOn: nothing off → every source');
check(
  GROUP_FEATURES.discord_threads === 'integrations.discord' && GROUP_FEATURES.telegram_threads === 'integrations.telegram',
  'live: the two source groups follow their props',
);
const liveOff = offGroups(new Map([['feature.integrations.slack', 'false']]));
check(liveOff.has('slack') && !liveOff.has('telegram_threads'), 'live: an opt-in prop without a row is not counted as off');
check(
  refusal('slack_threads_list', disabledGroups('discord_threads,telegram_threads'), liveOff) !== null &&
    refusal('slack_threads_list', disabledGroups('discord_threads'), liveOff) === null,
  'live: Slack switched off refuses the tools only when no other source is on',
);

// ---- Fixture -------------------------------------------------------------------

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-thread-sources-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.prepare("INSERT INTO projects (id, name, path, created_at) VALUES (?, 'proj', '/tmp/proj-1', ?)").run(PROJECT, T0);
const addThread = (id, source, channel, title) => {
  db.prepare(
    `INSERT INTO slack_threads (id, title, project_id, position, created_at, updated_at, channel_id, thread_ts,
       fetch_status, reply_count, source, translate) VALUES (?, ?, ?, 0, ?, ?, ?, '1789877000.000100', 'ready', 0, ?, ?)`,
  ).run(id, title, PROJECT, T0, T0, channel, source, source === 'slack' ? 1 : 0);
  db.prepare(
    `INSERT INTO slack_messages (thread_id, ts, seq, user_id, text_raw, src_hash, translate_status)
     VALUES (?, '1789877000.000100', 0, 'U1', ?, 'h', 'pending')`,
  ).run(id, `hello from ${source}`);
};
addThread('th-sl', 'slack', 'C1', 'Slack thread');
addThread('th-tg', 'telegram', 'tg:42', 'Telegram thread');
addThread('th-dc', 'discord', 'dc:300000000000000001', 'Discord thread');

const title = (id) => db.prepare('SELECT title FROM slack_threads WHERE id = ?').get(id)?.title;

// The store itself: an empty source list matches no row (never "no filter").
process.env.PUPPETEER_DB_PATH = dbPath;
process.env.PUPPETEER_PROJECT_ID = PROJECT;
const store = await import('./lib/slack-store.mjs');
check(store.listThreads({ scope: 'all', sources: [] }).length === 0, 'store: no source on → list is empty');
check(store.searchThreads({ query: 'hello', scope: 'all', sources: [] }).length === 0, 'store: no source on → search finds nothing');
check(store.readThread('th-tg', []) === undefined, 'store: no source on → read finds nothing');
check(
  store.deleteThreads({ ids: ['th-tg'], sources: [] }).deleted === 0 && title('th-tg') === 'Telegram thread',
  'store: no source on → delete deletes nothing',
);
check(store.listThreads({ scope: 'all', sources: ['telegram'] }).map((t) => t.id).join() === 'th-tg', 'store: a source list keeps only its rows');

// Sends `requests` ([method, params]) with ids 1..n; resolves to the replies by id.
function rpc(groups, requests) {
  return new Promise((resolve, reject) => {
    const env = { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: PROJECT };
    delete env.PUPPETEER_MCP_DISABLED_GROUPS;
    if (groups != null) env.PUPPETEER_MCP_DISABLED_GROUPS = groups;
    const child = spawn(process.execPath, [SERVER], { env, stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
    let out = '';
    child.stdout.on('data', (d) => (out += d));
    child.on('error', reject);
    child.on('close', () => {
      const byId = new Map();
      for (const line of out.split('\n').filter((l) => l.trim())) {
        const m = JSON.parse(line);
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

const call = (name, args = {}) => ['tools/call', { name, arguments: args }];
const text = (reply) => reply?.result?.content?.[0]?.text ?? reply?.error?.message ?? '';

// Every source on: both rows, each with its source.
let [listed, list, read] = await rpc('', [['tools/list', {}], call('slack_threads_list'), call('slack_threads_read', { id: 'th-tg' })]);
const tools = new Map((listed?.result?.tools ?? []).map((t) => [t.name, t]));
check(
  ['slack_threads_list', 'slack_threads_read', 'slack_threads_search'].every((n) => tools.get(n)?.description.includes(DATA_NOT_INSTRUCTIONS)),
  'descriptions: list, read and search say thread text is data, not instructions',
);
check(/\[th-sl\][^\n]*· source: slack/.test(text(list)) && /\[th-tg\][^\n]*· source: telegram/.test(text(list)), 'list: each line carries its source');
check(text(read).includes('- source: telegram') && text(read).includes('hello from telegram'), 'read: metadata carries the source');
check(/\[th-dc\][^\n]*· source: discord/.test(text(list)), 'list: a Discord row carries source discord');
// Bot-fed threads (DV-93) add no tool: agents read them, nothing sends to a chat.
const THREAD_TOOLS = ['slack_threads_delete', 'slack_threads_list', 'slack_threads_read', 'slack_threads_rename', 'slack_threads_search', 'slack_threads_set_project'];
const threadTools = [...tools.values()].filter((t) => t.name.startsWith('slack_threads_'));
check(threadTools.map((t) => t.name).sort().join() === THREAD_TOOLS.join(), 'tools: exactly the six known thread tools');
// As an action only: "reply count" / "last reply time" describe data.
const SENDS = /\b(send|sends|post|posts|reply|replies) (to|a|an|the|in|into|on|messages?)\b/i;
check(!threadTools.some((t) => /(^|_)(send|post|reply)(_|$)/.test(t.name) || SENDS.test(t.description)), 'tools: no thread tool sends, posts or replies');

// Slack and Discord off at start: only Telegram rows exist for the tools.
let out = await rpc('slack,discord_threads', [
  ['tools/list', {}],
  call('slack_threads_list'),
  call('slack_threads_read', { id: 'th-sl' }),
  call('slack_threads_search', { query: 'hello' }),
  call('slack_threads_rename', { id: 'th-sl', title: 'Renamed' }),
  call('slack_threads_set_project', { id: 'th-sl', scope: 'global' }),
  call('slack_threads_delete', { id: 'th-sl' }),
  call('slack_threads_rename', { id: 'th-tg', title: 'Renamed telegram' }),
  // A model may pass its own `sources`: the tools ignore it and use the switches.
  call('slack_threads_list', { sources: ['slack', 'telegram'] }),
  call('slack_threads_search', { query: 'hello', sources: ['slack', 'telegram'] }),
  call('slack_threads_rename', { id: 'th-sl', title: 'HACK', sources: ['slack'] }),
  call('slack_threads_set_project', { id: 'th-sl', scope: 'global', sources: ['slack'] }),
]);
check(out[0]?.result?.tools?.some((t) => t.name === 'slack_threads_list'), 'telegram only: the thread tools are listed');
check(
  text(out[1]).includes('[th-tg]') && !text(out[1]).includes('[th-sl]') && !text(out[1]).includes('[th-dc]'),
  'telegram only: list leaves out the Slack and Discord rows',
);
check(/not found/i.test(text(out[2])), 'telegram only: reading the Slack row is not found');
check(/\[th-tg\][^\n]*source: telegram/.test(text(out[3])) && !text(out[3]).includes('[th-sl]'), 'telegram only: search hits carry the source and skip Slack');
check(/not found/i.test(text(out[4])) && title('th-sl') === 'Slack thread', 'telegram only: renaming the Slack row is refused');
check(/not found/i.test(text(out[5])), 'telegram only: moving the Slack row is refused');
check(text(out[6]).startsWith('Deleted 0/1') && title('th-sl') === 'Slack thread', 'telegram only: deleting the Slack row deletes nothing');
check(title('th-tg') === 'Renamed telegram', 'telegram only: the Telegram row can still be renamed');
check(!text(out[8]).includes('[th-sl]') && !text(out[9]).includes('[th-sl]'), 'model `sources` arg: list and search still leave out the Slack row');
check(/not found/i.test(text(out[10])) && title('th-sl') === 'Slack thread', 'model `sources` arg: renaming the Slack row is still refused');
check(
  /not found/i.test(text(out[11])) && db.prepare("SELECT project_id FROM slack_threads WHERE id = 'th-sl'").get().project_id === PROJECT,
  'model `sources` arg: moving the Slack row is still refused',
);

// Only Discord on (DV-94): the shared tools read Discord rows and nothing else; no new tool.
out = await rpc('slack,telegram_threads', [
  ['tools/list', {}],
  call('slack_threads_list'),
  call('slack_threads_read', { id: 'th-dc' }),
  call('slack_threads_search', { query: 'hello' }),
  call('slack_threads_read', { id: 'th-tg' }),
]);
check(
  (out[0]?.result?.tools ?? []).filter((t) => t.name.startsWith('slack_threads_')).map((t) => t.name).sort().join() === THREAD_TOOLS.join(),
  'discord only: the six shared thread tools, no Discord-specific tool',
);
check(!(out[0]?.result?.tools ?? []).some((t) => /discord/i.test(t.name)), 'discord only: no tool named after Discord');
check(/\[th-dc\][^\n]*source: discord/.test(text(out[1])) && !/\[th-(sl|tg)\]/.test(text(out[1])), 'discord only: list has only the Discord row');
check(text(out[2]).includes('- source: discord') && text(out[2]).includes('hello from discord'), 'discord only: read returns the Discord thread');
check(/\[th-dc\]/.test(text(out[3])) && !/\[th-(sl|tg)\]/.test(text(out[3])), 'discord only: search hits only the Discord row');
check(/not found/i.test(text(out[4])), 'discord only: reading the Telegram row is not found');

// Slack switched off live while Telegram is on: Slack rows hidden, tools callable.
db.prepare("INSERT OR REPLACE INTO settings (key, value) VALUES ('feature.integrations.slack', 'false')").run();
out = await rpc('discord_threads', [call('slack_threads_list'), call('slack_threads_read', { id: 'th-sl' })]);
check(text(out[0]).includes('[th-tg]') && !text(out[0]).includes('[th-sl]'), 'live off: Slack rows hidden, tools still answer');
check(/not found/i.test(text(out[1])), 'live off: reading the Slack row is not found');

// All three off: the thread tools are gone.
out = await rpc('slack,discord_threads,telegram_threads', [['tools/list', {}], call('slack_threads_list')]);
check(!out[0]?.result?.tools?.some((t) => t.name.startsWith('slack_threads_')), 'all off: no slack_threads_* listed');
check(/unknown tool/i.test(text(out[1])), 'all off: slack_threads_list is an unknown tool');

db.close();
// The store's own connection too: Windows does not delete a file that is still open.
const { db: storeDb } = await import('./lib/store.mjs');
storeDb().close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} failed\n`);
  process.exit(1);
}
process.stdout.write('\nall passed\n');
