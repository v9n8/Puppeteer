#!/usr/bin/env node
// `sessions_recent`, `sessions_search`, `session_read` of the built-in
// `puppeteer` MCP server cover the current project only: no tool lists, finds
// or reads a session of another project, a session in the Trash, or anything
// at all when the run has no project. A session of another project reads the
// same as one that does not exist, so its id leaks nothing.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network.
//
// Usage: node sidecar-mcp/test-session-history.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';

const HERE = dirname(fileURLToPath(import.meta.url));
const SERVER = join(HERE, 'index.mjs');
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');
const T0 = '2026-01-01T00:00:00Z';

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

// ---- Fixture -------------------------------------------------------------------

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-session-history-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.exec(`INSERT INTO projects (id, name, path, created_at) VALUES
  ('p1', 'one', '${join(appData, 'p1')}', '${T0}'), ('p2', 'two', '${join(appData, 'p2')}', '${T0}')`);
// Every run has a transcript that mentions `needle`, so only the scope decides what is found.
const addRun = (id, project, title) => {
  const file = join(appData, `${id}.jsonl`);
  writeFileSync(file, `${JSON.stringify({ type: 'user', message: { role: 'user', content: `find the needle in ${id}` } })}\n`);
  db.prepare(
    "INSERT INTO runs (id, project_id, type, title, created_at, status, transcript_path) VALUES (?, ?, 'session', ?, ?, 'done', ?)",
  ).run(id, project, title, T0, file);
};
addRun('mine', 'p1', 'Mine');
addRun('trashed', 'p1', 'Trashed');
db.exec(`UPDATE runs SET deleted_at = '${T0}' WHERE id = 'trashed'`);
addRun('theirs', 'p2', 'Theirs');
// A side chat of `mine` (TU-09): hidden until it is kept as a session.
addRun('aside', 'p1', 'Aside');
db.exec("UPDATE runs SET side_of_run_id = 'mine' WHERE id = 'aside'");

// ---- Drive the server -------------------------------------------------------------

function drive(calls, env = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [SERVER], {
      env: { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: 'p1', ...env },
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    let out = '';
    child.stdout.on('data', (d) => (out += d));
    child.on('error', reject);
    child.on('close', () => {
      const byId = new Map();
      for (const line of out.split('\n').filter((l) => l.trim())) {
        const m = JSON.parse(line); // only JSON-RPC frames may reach stdout
        byId.set(m.id, m);
      }
      resolve(Object.fromEntries(calls.map(([label], i) => [label, byId.get(i + 1)])));
    });
    calls.forEach(([, method, name, args], i) => {
      const params = method === 'tools/call' ? { name, arguments: args } : {};
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: i + 1, method, params })}\n`);
    });
    child.stdin.end();
  });
}
const call = (label, name, args) => [label, 'tools/call', name, args];
const text = (reply) => reply?.result?.content?.[0]?.text ?? '';
const refused = (reply, re) => reply?.result?.isError === true && re.test(text(reply));
const ok = (reply) => reply?.result && !reply.result.isError;

// The input schemas offer no other scope, and the descriptions say so.
let out = await drive([['list', 'tools/list']]);
const tools = new Map((out.list?.result?.tools ?? []).map((t) => [t.name, t]));
for (const name of ['sessions_recent', 'sessions_search']) {
  const t = tools.get(name);
  check(t && !('scope' in (t.inputSchema?.properties ?? {})), `${name}: no scope property`);
  check(/current project only/i.test(t?.description ?? ''), `${name}: description says current project only`);
}

// Listing and search show the current project's live sessions only.
out = await drive([
  call('recent', 'sessions_recent', {}),
  call('recent-project', 'sessions_recent', { scope: 'project' }),
  call('search', 'sessions_search', { query: 'needle' }),
  call('recent-all', 'sessions_recent', { scope: 'all' }),
  call('search-all', 'sessions_search', { query: 'needle', scope: 'all' }),
]);
check(ok(out.recent) && text(out.recent).includes('[mine]'), "sessions_recent: lists the project's session");
check(!/theirs|trashed/.test(text(out.recent)), 'sessions_recent: no other project, no trash');
check(!/aside/.test(text(out.recent)), 'sessions_recent: no side chat');
check(ok(out['recent-project']) && text(out['recent-project']).includes('[mine]'), 'sessions_recent: scope="project" still works');
check(ok(out.search) && text(out.search).includes('[mine]'), "sessions_search: finds the project's session");
check(!/theirs|trashed/.test(text(out.search)), 'sessions_search: no other project, no trash');
check(refused(out['recent-all'], /current project only/), 'sessions_recent: scope="all" is refused');
check(refused(out['search-all'], /current project only/), 'sessions_search: scope="all" is refused');

// Reading: another project's session, a trashed one and an unknown id all read the same.
out = await drive([
  call('own', 'session_read', { run_id: 'mine' }),
  call('other', 'session_read', { run_id: 'theirs' }),
  call('trash', 'session_read', { run_id: 'trashed' }),
  call('unknown', 'session_read', { run_id: 'nope' }),
]);
check(ok(out.own) && text(out.own).startsWith('# Mine') && text(out.own).includes('needle'), 'session_read: own session reads');
check(text(out.other) === 'No session theirs in this project.', 'session_read: another project reads as missing');
check(text(out.trash) === 'No session trashed in this project.', 'session_read: a trashed session reads as missing');
check(text(out.unknown) === 'No session nope in this project.', 'session_read: unknown id, same message');

// No current project: every tool fails closed.
out = await drive(
  [
    call('recent', 'sessions_recent', {}),
    call('search', 'sessions_search', { query: 'needle' }),
    call('read', 'session_read', { run_id: 'mine' }),
  ],
  { PUPPETEER_PROJECT_ID: '' },
);
for (const label of ['recent', 'search', 'read']) {
  check(refused(out[label], /PUPPETEER_PROJECT_ID is not set/), `no project: ${label} is refused`);
}

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} failure(s)\n`);
  process.exit(1);
}
process.stdout.write('\nall session-history checks passed\n');
