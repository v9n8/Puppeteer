#!/usr/bin/env node
// Smoke test for the work fields of notes in the built-in `puppeteer` MCP server
// (migration 0048): notes_create / notes_update write due_date, due_time,
// priority and status with the app's rules (absent = keep, null or "" = clear,
// clearing the date clears the time, a bad value writes nothing), notes_read /
// notes_list show them, notes_list filters by status. Secret notes never appear.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs` over
// stdio. No network.
//
// Usage: node sidecar-mcp/test-notes-fields.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';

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

// ---- Fixture -------------------------------------------------------------------

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-notes-fields-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.prepare("INSERT INTO projects (id, name, path, created_at) VALUES (?, 'proj', '/tmp/proj-1', ?)").run(PROJECT, T0);
db.prepare("INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES ('proj-trash', 'old', '/tmp/old', ?, ?)").run(T0, T0);
const insNote = db.prepare(
  `INSERT INTO notes (id, title, content, project_id, position, created_at, updated_at, due_date, due_time, priority, status, reminded_for)
   VALUES (?, ?, 'body', ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
);
insNote.run('n-todo', 'Todo', PROJECT, 0, T0, T0, '2026-12-10', '17:30', 1, 'todo', '2026-12-10 17:30');
insNote.run('n-prog', 'Prog', PROJECT, 1, T0, T0, null, null, 2, 'in_progress', null);
insNote.run('n-done', 'Done', PROJECT, 2, T0, T0, null, null, null, 'done', null);
insNote.run('n-plain', 'Plain', PROJECT, 3, T0, T0, null, null, null, null, null);
insNote.run('n-bad', 'Bad', PROJECT, 4, T0, T0, null, null, 3, 'todo', null);

const note = (id) => db.prepare('SELECT * FROM notes WHERE id = ?').get(id);
const fields = (id) => {
  const n = note(id);
  return n && { due_date: n.due_date, due_time: n.due_time, priority: n.priority, status: n.status };
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// ---- Drive the server -------------------------------------------------------------

/** Run `calls` ([label, tool, args]) in order in one server process; label → { text, isError }. */
function drive(calls) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [SERVER], {
      env: { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: PROJECT },
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    let out = '';
    child.stdout.on('data', (d) => (out += d));
    child.on('error', reject);
    child.on('close', () => {
      const byId = new Map();
      for (const line of out.split('\n').filter((l) => l.trim())) {
        try {
          const m = JSON.parse(line);
          byId.set(m.id, m);
        } catch {
          /* not a frame */
        }
      }
      resolve(
        Object.fromEntries(
          calls.map(([label], i) => {
            const r = byId.get(i + 1)?.result;
            return [label, { text: r?.content?.[0]?.text ?? '', isError: !!r?.isError }];
          }),
        ),
      );
    });
    calls.forEach(([, name, args], i) => {
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: i + 1, method: 'tools/call', params: { name, arguments: args } })}\n`);
    });
    child.stdin.end();
  });
}

const beforeBad = { ...note('n-bad') };
const out = await drive([
  ['create', 'notes_create', { title: 'Task', content: 'do it', due_date: '2026-12-20', due_time: '08:30', priority: 2, status: 'in_progress' }],
  ['create-plain', 'notes_create', { content: 'just a note' }],
  ['create-bad', 'notes_create', { content: 'never stored', due_time: '09:00' }],
  ['status-only', 'notes_update', { id: 'n-prog', status: 'done' }],
  ['done-and-clear', 'notes_update', { id: 'n-todo', status: 'done', due_date: null }],
  ['empty-clears', 'notes_update', { id: 'n-done', status: '' }],
  ['bad-priority', 'notes_update', { id: 'n-bad', title: 'Renamed', priority: 4 }],
  ['bad-status', 'notes_update', { id: 'n-bad', status: 'blocked' }],
  ['bad-time', 'notes_update', { id: 'n-bad', due_time: '09:00' }],
  ['bad-date', 'notes_update', { id: 'n-bad', due_date: '2026-13-01' }],
  ['bad-day', 'notes_update', { id: 'n-bad', due_date: '2026-02-30' }],
  ['nothing', 'notes_update', { id: 'n-bad' }],
  ['set-deadline', 'notes_update', { id: 'n-plain', due_date: '2026-12-11', due_time: '9:05' }],
  ['read', 'notes_read', { id: 'n-bad' }],
  ['list', 'notes_list', {}],
  ['list-prog', 'notes_list', { status: 'in_progress' }],
  ['list-none', 'notes_list', { status: 'none' }],
  ['list-bad', 'notes_list', { status: 'blocked' }],
  ['create-trashed', 'notes_create', { content: 'never in the Trash', project: 'proj-trash' }],
  ['move-trashed', 'notes_set_project', { id: 'n-plain', project: 'proj-trash' }],
]);

// Create stores the fields; a bad field creates nothing.
const created = out.create.text.match(/Created note (\S+)\./)?.[1];
check(
  created && same(fields(created), { due_date: '2026-12-20', due_time: '08:30', priority: 2, status: 'in_progress' }),
  'notes_create: the four fields are stored',
);
const plain = out['create-plain'].text.match(/Created note (\S+)\./)?.[1];
check(plain && same(fields(plain), { due_date: null, due_time: null, priority: null, status: null }), 'notes_create: no fields = plain note');
check(
  out['create-bad'].isError && out['create-bad'].text.includes('due_time_needs_date') &&
    !db.prepare("SELECT 1 FROM notes WHERE content = 'never stored'").get(),
  'notes_create: a bad field is an error and no note is created',
);

// Only status changes.
check(same(fields('n-prog'), { due_date: null, due_time: null, priority: 2, status: 'done' }), 'notes_update: status only, priority kept');
check(note('n-prog').title === 'Prog' && note('n-prog').updated_at !== T0, 'notes_update: title kept, updated_at bumped');

// Done + clear deadline → time and reminder mark cleared too.
const todo = note('n-todo');
check(
  todo.status === 'done' && todo.due_date === null && todo.due_time === null && todo.priority === 1,
  'notes_update: status done and due_date null clear date and time',
);
check(todo.reminded_for === null, 'notes_update: a changed deadline drops the reminder mark');
check(note('n-done').status === null, 'notes_update: status "" clears it');

// Every bad value is an error and nothing is written (not even the title).
for (const [label, code] of [
  ['bad-priority', 'invalid_priority'],
  ['bad-status', 'invalid_status'],
  ['bad-time', 'due_time_needs_date'],
  ['bad-date', 'invalid_due_date'],
  ['bad-day', 'invalid_due_date'],
]) {
  check(out[label].isError && out[label].text.includes(code), `notes_update ${label}: error ${code}`);
}
check(out.nothing.isError, 'notes_update: nothing to change is an error');
check(same(note('n-bad'), beforeBad), 'notes_update: refused calls left the note untouched');
check(out['set-deadline'].isError && fields('n-plain').due_date === null, 'notes_update: "9:05" is not HH:mm (same rule as the app)');

// Read and list show the fields.
check(out.read.text.includes('- fields: P3 · todo\n'), 'notes_read: shows the set fields');
check(
  out.list.text.includes(`[${created}] Task — do it (updated `) && out.list.text.includes('· due 2026-12-20 08:30 · P2 · in_progress'),
  'notes_list: shows deadline, priority and status',
);
const plainLine = out.list.text.split('\n').find((l) => l.includes('[n-plain]')) ?? '';
check(plainLine.endsWith(`(updated ${T0})`), 'notes_list: a note without fields has no field text');

// Status filter.
const ids = (text) => [...text.matchAll(/^- \[([^\]]+)\]/gm)].map((m) => m[1]).sort();
check(same(ids(out['list-prog'].text), [created].sort()), 'notes_list status=in_progress: only in-progress notes');
check(same(ids(out['list-none'].text), ['n-done', 'n-plain', plain].sort()), 'notes_list status=none: only notes without status');
check(out['list-bad'].isError && out['list-bad'].text.includes('invalid_status'), 'notes_list: an unknown status filter is an error');

// Secret notes live in the Keychain vault; SQLite has no table for them and
// the notes tools read nothing but SQLite.
const tables = db.prepare("SELECT name FROM sqlite_master WHERE type = 'table'").all().map((r) => r.name);
// RV-24 keeps reminder bookkeeping for secret notes in two tables that hold only a sha256 key and
// dates, never note content. The opt-in public deadline reminder adds a third: an opaque handle
// (sha256) and the deadline of each note whose owner turned it on. Each is exempt from the name
// check only while its columns stay exactly these.
const reminderTables = {
  secret_note_reminder_marks: ['created_at', 'mark_key'],
  secret_note_reminder_state: ['id', 'waiting_until'],
  secret_note_public_reminders: ['due_date', 'due_time', 'handle'],
};
for (const [table, expected] of Object.entries(reminderTables)) {
  const columns = db.prepare(`PRAGMA table_info(${table})`).all().map((c) => c.name).sort();
  check(same(columns, expected), `${table} has only its expected columns (no note content column)`);
}
check(
  !tables.some((t) => !(t in reminderTables) && /secret_note|vault/i.test(t)),
  'SQLite has no secret notes table',
);
const sources = ['lib/note-tools.mjs', 'lib/note-fields.mjs', 'lib/store.mjs'].map((f) => readFileSync(join(HERE, f), 'utf8'));
check(
  sources.every((s) => !/child_process|keychain|secret_vault|secret_note_|security find/i.test(s.replace(/^\s*(\/\/|\*).*$/gm, ''))),
  'the notes tools never spawn a process, touch the Keychain or read a secret note table',
);
check(ids(out.list.text).length === 7, 'notes_list: exactly the regular notes');

// A project in the Trash takes no notes (by id; by name it is never found).
check(
  out['create-trashed'].isError && out['create-trashed'].text.includes('project_trashed') &&
    !db.prepare("SELECT 1 FROM notes WHERE content = 'never in the Trash'").get(),
  'notes_create: a trashed project is refused and no note is created',
);
check(
  out['move-trashed'].isError && out['move-trashed'].text.includes('project_trashed') && note('n-plain').project_id === PROJECT,
  'notes_set_project: a trashed project is refused and the note stays put',
);

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
