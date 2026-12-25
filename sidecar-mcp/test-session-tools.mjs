#!/usr/bin/env node
// `session_flag_set`, `session_archive` of the built-in `puppeteer` MCP server:
// an agent flags or archives OTHER finished sessions of its own project only.
// Refused for itself, its conductor, a running session (or, to archive, one with
// a running worker), a session of another project or in the Trash, and a flag
// the project cannot use. A conductor's archive takes its workers like the app's
// (src-tauri/src/commands/run_archive.rs). No tool deletes a session.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network.
//
// Usage: node sidecar-mcp/test-session-tools.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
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

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-session-tools-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.exec(`INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'one', '/tmp/p1', '${T0}'), ('p2', 'two', '/tmp/p2', '${T0}')`);
const addRun = (id, project, extra = {}) => {
  const row = { status: 'done', conductor_run_id: null, ...extra };
  db.prepare("INSERT INTO runs (id, project_id, type, created_at, status, conductor_run_id) VALUES (?, ?, 'session', ?, ?, ?)").run(
    id,
    project,
    T0,
    row.status,
    row.conductor_run_id,
  );
};
// `me` is the calling session, a worker of conductor `boss`.
addRun('boss', 'p1');
addRun('me', 'p1', { status: 'running', conductor_run_id: 'boss' });
addRun('old', 'p1');
addRun('busy', 'p1', { status: 'running' });
addRun('c', 'p1');
addRun('w1', 'p1', { conductor_run_id: 'c' });
addRun('w2', 'p1', { conductor_run_id: 'c' });
addRun('cbusy', 'p1');
addRun('wbusy', 'p1', { status: 'running', conductor_run_id: 'cbusy' });
addRun('trashed', 'p1');
db.exec(`UPDATE runs SET deleted_at = '${T0}' WHERE id = 'trashed'`);
addRun('theirs', 'p2');
// A side chat of `old` (TU-09) reads as missing.
addRun('aside', 'p1');
db.exec("UPDATE runs SET side_of_run_id = 'old' WHERE id = 'aside'");
// Flags: the shared defaults (migration 0025), one of p1's own, one of p2's, a shared one p1 hides,
// and one of p1's own in the Trash.
db.exec(`INSERT INTO session_flags (id, project_id, name, color, position, created_at, updated_at, deleted_at) VALUES
  ('mine', 'p1', 'Release', 'info', 0, '${T0}', '${T0}', NULL),
  ('other', 'p2', 'Other team', 'info', 0, '${T0}', '${T0}', NULL),
  ('hidden', NULL, 'Hidden one', 'info', 9, '${T0}', '${T0}', NULL),
  ('gone', 'p1', 'Trashed one', 'info', 1, '${T0}', '${T0}', '${T0}')`);
db.exec("INSERT INTO project_hidden_flags (project_id, flag_id) VALUES ('p1', 'hidden')");

// ---- Drive the server -------------------------------------------------------------

function drive(calls, env = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [SERVER], {
      env: { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'me', ...env },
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
const flagOf = (id) => db.prepare('SELECT flag_id FROM runs WHERE id = ?').get(id).flag_id;
const archivedAt = (id) => db.prepare('SELECT archived_at FROM runs WHERE id = ?').get(id).archived_at;

// R5: two write tools on sessions, none that deletes one.
let out = await drive([['list', 'tools/list']]);
const names = (out.list?.result?.tools ?? []).map((t) => t.name);
check(names.includes('session_flag_set') && names.includes('session_archive'), 'tools/list: both tools are there');
check(!names.some((n) => /^sessions?_/.test(n) && /delete|trash|purge|remove/.test(n)), 'tools/list: no tool deletes a session');

// Flags.
out = await drive([
  call('by-name', 'session_flag_set', { run_id: 'old', flag: 'in REVIEW' }),
  call('own', 'session_flag_set', { run_id: 'c', flag: 'Release' }),
  call('by-id', 'session_flag_set', { run_id: 'w1', flag: 'backlog' }),
  call('other-project-flag', 'session_flag_set', { run_id: 'w2', flag: 'other' }),
  call('hidden-flag', 'session_flag_set', { run_id: 'w2', flag: 'Hidden one' }),
  call('unknown-flag', 'session_flag_set', { run_id: 'w2', flag: 'Nope' }),
  call('trashed-by-id', 'session_flag_set', { run_id: 'w2', flag: 'gone' }),
  call('trashed-by-name', 'session_flag_set', { run_id: 'w2', flag: 'Trashed one' }),
]);
check(!out['by-name']?.result?.isError && flagOf('old') === 'in_review', 'flag: a shared flag by name, any case');
check(flagOf('c') === 'mine' && flagOf('w1') === 'backlog', "flag: the project's own flag, and a flag by id");
check(
  refused(out['other-project-flag'], /No flag "other" in this project/) && !/Other team/.test(text(out['other-project-flag'])) && flagOf('w2') === null,
  "flag: another project's flag reads as unknown, its name not told",
);
check(refused(out['hidden-flag'], /hides/) && flagOf('w2') === null, 'flag: a flag the project hides is refused');
check(refused(out['unknown-flag'], /No flag "Nope".*In Review.*Release/), 'flag: an unknown name lists the usable flags');
check(!/Trashed one/.test(text(out['unknown-flag'])), 'flag: the list of usable flags leaves out one in the Trash');
check(
  refused(out['trashed-by-id'], /No flag "gone"/) && refused(out['trashed-by-name'], /No flag "Trashed one"/) && flagOf('w2') === null,
  'flag: a flag in the Trash reads as unknown, by id and by name',
);
out = await drive([call('clear', 'session_flag_set', { run_id: 'old', flag: '' })]);
check(!out.clear?.result?.isError && flagOf('old') === null, 'flag: an empty flag clears it');

// R3: refusals, for both tools.
out = await drive([
  call('self-flag', 'session_flag_set', { run_id: 'me', flag: 'Done' }),
  call('self-archive', 'session_archive', { run_id: 'me' }),
  call('conductor', 'session_archive', { run_id: 'boss' }),
  call('running-flag', 'session_flag_set', { run_id: 'busy', flag: 'Done' }),
  call('running', 'session_archive', { run_id: 'busy' }),
  call('worker-running', 'session_archive', { run_id: 'cbusy' }),
  call('other-project', 'session_archive', { run_id: 'theirs' }),
  call('other-project-flag-run', 'session_flag_set', { run_id: 'theirs', flag: 'Done' }),
  call('trash', 'session_archive', { run_id: 'trashed' }),
  call('side-chat', 'session_archive', { run_id: 'aside' }),
]);
check(refused(out['self-flag'], /own/) && refused(out['self-archive'], /own|itself/), 'refused: the calling session itself');
check(refused(out.conductor, /conductor/), "refused: the caller's conductor (it would take the caller along)");
check(refused(out['running-flag'], /running/) && refused(out.running, /running/), 'refused: a running session');
check(refused(out['worker-running'], /worker/), 'refused: archiving a session with a running worker');
check(refused(out['other-project'], /No session theirs in this project/), 'refused: a session of another project');
check(refused(out['other-project-flag-run'], /No session/) && flagOf('theirs') === null, 'refused: flagging another project');
check(refused(out.trash, /Trash/), 'refused: a session in the Trash');
check(refused(out['side-chat'], /No session aside in this project/), 'refused: a side chat reads as missing');
const untouched = ['me', 'boss', 'busy', 'cbusy', 'wbusy', 'theirs', 'trashed', 'aside'].every((id) => archivedAt(id) === null && flagOf(id) === null);
check(untouched, 'refused: nothing written');

// R2: archive with the cascade, unarchive brings back that set only.
db.exec("UPDATE runs SET archived_at = '2026-02-01T00:00:00+00:00' WHERE id = 'w2'");
out = await drive([call('archive', 'session_archive', { run_id: 'c' }), call('again', 'session_archive', { run_id: 'c', archived: true })]);
const stamp = archivedAt('c');
check(!out.archive?.result?.isError && /Archived session c with 1 worker/.test(text(out.archive)), 'archive: the reply counts the worker');
check(stamp && archivedAt('w1') === stamp && archivedAt('w2') === '2026-02-01T00:00:00+00:00', 'archive: the conductor and its worker share one stamp');
check(/already archived/.test(text(out.again)) && archivedAt('c') === stamp, 'archive: again changes nothing');
check(/^\d{4}-\d{2}-\d{2}T[\d:.]+\+00:00$/.test(stamp), "archive: the stamp in chrono's RFC 3339 shape");
out = await drive([call('unarchive', 'session_archive', { run_id: 'c', archived: false })]);
check(!out.unarchive?.result?.isError && archivedAt('c') === null && archivedAt('w1') === null, 'unarchive: the session and its worker come back');
check(archivedAt('w2') === '2026-02-01T00:00:00+00:00', 'unarchive: a worker archived on its own stays');

out = await drive([call('no-project', 'session_archive', { run_id: 'old' })], { PUPPETEER_PROJECT_ID: '' });
check(out['no-project']?.result?.isError === true && archivedAt('old') === null, 'refused: no current project');

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
