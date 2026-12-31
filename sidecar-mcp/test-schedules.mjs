#!/usr/bin/env node
// `schedule_propose` of the built-in `puppeteer` MCP server (migration 0007,
// src-tauri/src/schedules): an agent can only PROPOSE a schedule — the row is
// off, marked proposed, in plan mode, in the current project — with a timing in
// the JSON shape `schedules::Timing` reads, the proposing Session and the
// Project's engine. Bad timings write nothing, and pending proposals are capped.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network.
//
// Usage: node sidecar-mcp/test-schedules.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { MAX_PENDING_PROPOSALS, proposalEngine, timingOf } from './lib/schedule-tools.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const SERVER = join(HERE, 'index.mjs');
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');
const PROJECT = 'proj-1';
const T0 = '2026-01-01T00:00:00Z';
// The sidecar's "now" for the pure checks: 2026-01-01 12:00 on this machine's clock.
const NOW = new Date(2026, 0, 1, 12, 0);

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};
const throws = (fn) => {
  try {
    fn();
    return null;
  } catch (e) {
    return e.message;
  }
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// ---- Pure helpers ----------------------------------------------------------------

// The JSON written is the one `schedules::Timing` reads: the same literals as the Rust test
// `timing_json_is_the_shape_the_mcp_tool_writes`.
const json = (args) => JSON.stringify(timingOf(args, NOW));
check(json({ every_minutes: 30 }) === '{"kind":"interval","every_minutes":30}', 'timing: every_minutes → interval');
check(json({ every_minutes: 240, anchor: '08:00' }) === '{"kind":"interval","every_minutes":240,"anchor":"08:00"}', 'timing: every_minutes + anchor → interval from a fixed time');
check(json({ every_minutes: 1440, anchor: ' 00:00 ' }) === '{"kind":"interval","every_minutes":1440,"anchor":"00:00"}', 'timing: anchor up to a day');
check(json({ at: '08:30' }) === '{"kind":"daily","times":["08:30"]}', 'timing: at → daily');
check(json({ at: ['17:00', '08:30', '08:30'] }) === '{"kind":"daily","times":["08:30","17:00"]}', 'timing: several times → daily, sorted, deduped');
check(
  json({ at: ['08:30', '17:00'], weekdays: [3, 1] }) === '{"kind":"weekly","weekdays":[1,3],"times":["08:30","17:00"]}',
  'timing: several times + weekdays → weekly',
);
check(same(timingOf({ at: '08:30', weekdays: [5, 1, 1] }, NOW), { kind: 'weekly', weekdays: [1, 5], times: ['08:30'] }), 'timing: at + weekdays → weekly, sorted, deduped');
check(same(timingOf({ at: Array.from({ length: 12 }, (_, h) => `${String(h).padStart(2, '0')}:00`) }, NOW).times.length, 12), 'timing: twelve times');
check(same(timingOf({ once_at: '2026-11-09T07:15' }, NOW), { kind: 'once', at: '2026-11-09T07:15' }), 'timing: once_at → once');
check(same(timingOf({ once_at: '2026-01-01T12:01' }, NOW), { kind: 'once', at: '2026-01-01T12:01' }), 'timing: once_at a minute ahead');
check(same(timingOf({ once_at: '2028-02-29T10:00' }, NOW), { kind: 'once', at: '2028-02-29T10:00' }), 'timing: once_at on a leap day');
for (const [label, args] of [
  ['none', {}],
  ['two kinds', { every_minutes: 5, at: '08:00' }],
  ['weekdays alone', { weekdays: [1] }],
  ['interval 0', { every_minutes: 0 }],
  ['interval over a week', { every_minutes: 7 * 24 * 60 + 1 }],
  ['interval not whole', { every_minutes: 1.5 }],
  ['time 8:30', { at: '8:30' }],
  ['time 24:00', { at: '24:00' }],
  ['weekday 7', { at: '08:00', weekdays: [7] }],
  ['once with seconds', { once_at: '2026-11-09T07:15:00' }],
  ['once as words', { once_at: 'tomorrow' }],
  ['once in the past', { once_at: '2025-12-31T09:00' }],
  ['once at now', { once_at: '2026-01-01T12:00' }],
  ['once on 30 February', { once_at: '2026-02-30T10:00' }],
  ['once on 29 February of a common year', { once_at: '2026-02-29T10:00' }],
  ['once in month 13', { once_at: '2026-13-01T10:00' }],
  ['empty weekdays', { at: '08:00', weekdays: [] }],
  ['empty weekdays alone', { weekdays: [] }],
  ['weekday -1', { at: '08:00', weekdays: [-1] }],
  ['no times', { at: [] }],
  ['thirteen times', { at: Array.from({ length: 13 }, (_, h) => `${String(h).padStart(2, '0')}:00`) }],
  ['a bad time in the list', { at: ['08:30', '8:45'] }],
  ['anchor alone', { anchor: '08:00' }],
  ['anchor 24:00', { every_minutes: 60, anchor: '24:00' }],
  ['anchor 8:00', { every_minutes: 60, anchor: '8:00' }],
  ['anchor past a day', { every_minutes: 1441, anchor: '08:00' }],
  ['anchor with at', { at: '08:00', anchor: '08:00' }],
  ['anchor with once_at', { once_at: '2026-11-09T07:15', anchor: '08:00' }],
]) {
  check(throws(() => timingOf(args, NOW)) != null, `timing rejected: ${label}`);
}
check(/past/.test(throws(() => timingOf({ once_at: '2025-12-31T09:00' }, NOW)) ?? ''), 'timing: a past once_at says so');
check(/0 \(Sunday\) … 6 \(Saturday\)/.test(throws(() => timingOf({ at: '08:00', weekdays: [7] }, NOW)) ?? ''), 'timing: weekday 7 is out of range');

// ---- Fixture -------------------------------------------------------------------

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-schedules-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.prepare("INSERT INTO projects (id, name, path, created_at) VALUES (?, 'proj', '/tmp/proj-1', ?)").run(PROJECT, T0);

// ---- Drive the server -------------------------------------------------------------

function drive(calls, env = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [SERVER], {
      env: { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: PROJECT, PUPPETEER_RUN_ID: '', ...env },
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
    calls.forEach(([, name, args], i) =>
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: i + 1, method: 'tools/call', params: { name, arguments: args } })}\n`),
    );
    child.stdin.end();
  });
}
const text = (reply) => reply?.result?.content?.[0]?.text ?? '';
const count = () => db.prepare('SELECT COUNT(*) AS n FROM schedules').get().n;

let out = await drive([
  ['daily', 'schedule_propose', { name: 'Morning PRs', prompt: 'Review the open PRs', at: ['17:00', '08:30'], weekdays: [1, 3] }],
  ['bad', 'schedule_propose', { name: 'Broken', prompt: 'x', at: '8:30' }],
  ['no-prompt', 'schedule_propose', { name: 'Empty', prompt: '  ', every_minutes: 30 }],
  ['past', 'schedule_propose', { name: 'Gone', prompt: 'x', once_at: '2020-01-01T09:00' }],
  ['no-days', 'schedule_propose', { name: 'Never', prompt: 'x', at: '08:30', weekdays: [] }],
], { PUPPETEER_RUN_ID: 'run-1' });
const rows = db.prepare('SELECT * FROM schedules').all();
check(rows.length === 1, 'propose: one row written, the bad ones none');
const r = rows[0];
check(r.enabled === 0 && r.proposed === 1 && r.next_run_at === null, 'propose: off, proposed, nothing scheduled');
check(r.consecutive_failures === 0 && r.paused_reason === null, 'propose: no failures counted, not paused');
check(r.catch_up === 'within_2h', 'propose: the default missed-slot policy');
check(r.project_id === PROJECT && r.permission_mode === 'plan' && r.engine === 'claude', "propose: current project, plan mode, the Project's engine");
check(r.proposed_by_run_id === 'run-1', 'propose: the proposing Session is kept');
check(r.timing === '{"kind":"weekly","weekdays":[1,3],"times":["08:30","17:00"]}', 'propose: timing in the Rust shape');
check(/^Proposed schedule "Morning PRs" \(id [0-9a-f-]{36}\)\. It is OFF/.test(text(out.daily)), 'propose: reply says it is off');
check(out.bad?.result?.isError === true && /`at` must be HH:MM/.test(text(out.bad)), 'propose: bad time is a tool error');
check(out['no-prompt']?.result?.isError === true, 'propose: empty prompt is a tool error');
check(out.past?.result?.isError === true && /past/.test(text(out.past)), 'propose: a one-time slot in the past is a tool error');
check(out['no-days']?.result?.isError === true && /weekdays/.test(text(out['no-days'])), 'propose: an empty weekday list is a tool error');

out = await drive([['no-run', 'schedule_propose', { name: 'Outside a session', prompt: 'p', every_minutes: 5 }]]);
const noRun = db.prepare("SELECT proposed_by_run_id FROM schedules WHERE name = 'Outside a session'").get();
check(!out['no-run']?.result?.isError && noRun?.proposed_by_run_id === null, 'propose: no run id → no source Session');
db.prepare("DELETE FROM schedules WHERE name = 'Outside a session'").run();

// The engine as the app would pick it: Project override, else app default, else claude; one it does not know stays NULL.
const setEngines = (project, app) => {
  db.prepare('UPDATE projects SET default_engine_override = ? WHERE id = ?').run(project, PROJECT);
  if (app === undefined) db.prepare("DELETE FROM settings WHERE key = 'default_engine'").run();
  else db.prepare("INSERT INTO settings (key, value) VALUES ('default_engine', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value").run(app);
};
for (const [project, app, want] of [
  ['codex', 'claude', 'codex'],
  [null, 'codex', 'codex'],
  [null, ' codex ', 'codex'],
  ['', 'codex', 'codex'],
  [null, undefined, 'claude'],
  [null, '', 'claude'],
  [null, 'gemini', null],
  ['gemini', 'codex', null],
  ['Codex', 'claude', null],
]) {
  setEngines(project, app);
  check(proposalEngine(db, PROJECT) === want, `engine: override ${JSON.stringify(project)}, app ${JSON.stringify(app)} → ${want}`);
}
setEngines('codex', 'claude');
out = await drive([['codex', 'schedule_propose', { name: 'On codex', prompt: 'p', every_minutes: 5 }]]);
check(db.prepare("SELECT engine FROM schedules WHERE name = 'On codex'").get()?.engine === 'codex', "propose: writes the Project's override");
db.prepare("DELETE FROM schedules WHERE name = 'On codex'").run();
setEngines(null, 'claude');

out = await drive([['no-project', 'schedule_propose', { name: 'n', prompt: 'p', every_minutes: 5 }]], { PUPPETEER_PROJECT_ID: '' });
check(out['no-project']?.result?.isError === true && count() === 1, 'propose: needs a current project');

out = await drive([['hidden', 'schedule_propose', { name: 'n', prompt: 'p', every_minutes: 5 }]], { PUPPETEER_MCP_DISABLED_GROUPS: 'schedules' });
check(out.hidden?.error?.message === 'Unknown tool: schedule_propose' && count() === 1, 'switch off: the tool is unknown, nothing written');

// Pending proposals are capped app-wide; a reviewed one (proposed = 0) does not count.
const fill = Array.from({ length: MAX_PENDING_PROPOSALS }, (_, i) => [`p${i}`, 'schedule_propose', { name: `n${i}`, prompt: 'p', every_minutes: 60 }]);
out = await drive(fill);
const capped = out[`p${MAX_PENDING_PROPOSALS - 1}`];
check(count() === MAX_PENDING_PROPOSALS && capped?.result?.isError === true && /waiting for review/.test(text(capped)), 'cap: the proposal past the cap is refused');
db.prepare('UPDATE schedules SET proposed = 0 WHERE id = ?').run(r.id);
out = await drive([['after-review', 'schedule_propose', { name: 'n', prompt: 'p', every_minutes: 60 }]]);
check(!out['after-review']?.result?.isError && count() === MAX_PENDING_PROPOSALS + 1, 'cap: reviewing one frees a slot');
// A proposal of a project in the trash is hidden in Schedules, so it frees its slot too.
db.prepare("INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES ('gone', 'gone', '/tmp/gone', ?, ?)").run(T0, T0);
db.prepare("UPDATE schedules SET project_id = 'gone' WHERE id = (SELECT id FROM schedules WHERE proposed = 1 LIMIT 1)").run();
out = await drive([['after-trash', 'schedule_propose', { name: 'n', prompt: 'p', every_minutes: 60 }]]);
check(!out['after-trash']?.result?.isError && count() === MAX_PENDING_PROPOSALS + 2, 'cap: a proposal in the trash frees a slot');
// A proposal moved to the Trash itself is hidden too, so it frees its slot.
db.prepare('UPDATE schedules SET deleted_at = ? WHERE id = (SELECT id FROM schedules WHERE proposed = 1 AND project_id = ? LIMIT 1)').run(T0, PROJECT);
out = await drive([['after-own-trash', 'schedule_propose', { name: 'n', prompt: 'p', every_minutes: 60 }]]);
check(!out['after-own-trash']?.result?.isError && count() === MAX_PENDING_PROPOSALS + 3, 'cap: a proposal in the Trash frees a slot');

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
