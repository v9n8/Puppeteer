#!/usr/bin/env node
// Notes in the Trash, seen from the built-in `puppeteer` MCP server: notes_delete moves a note
// to the Trash (stamps `deleted_at`, keeps its session links), and every other notes_* tool
// treats a note in the Trash as gone — notes_list / notes_search / notes_read do not show it,
// notes_append / notes_update / notes_set_project / notes_reorder refuse it.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs` over stdio.
// No network.
//
// Usage: node sidecar-mcp/test-notes-trash.mjs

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

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-notes-trash-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.prepare("INSERT INTO projects (id, name, path, created_at) VALUES (?, 'proj', '/tmp/proj-1', ?)").run(PROJECT, T0);
db.prepare(
  "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('r1', ?, 'session', 'done', 'claude', ?)",
).run(PROJECT, T0);
const insNote = db.prepare(
  `INSERT INTO notes (id, title, content, project_id, position, created_at, updated_at)
   VALUES (?, ?, ?, ?, ?, ?, ?)`,
);
insNote.run('n-keep', 'Keep note', 'body', PROJECT, 0, T0, T0);
insNote.run('n-gone', 'Gone note', 'body', PROJECT, 1, T0, T0);
insNote.run('n-two', 'Two note', 'body', PROJECT, 2, T0, T0);
db.prepare(
  "INSERT INTO note_runs (note_id, run_id, project_id, source, linked_at) VALUES ('n-gone', 'r1', ?, 'manual', ?)",
).run(PROJECT, T0);

const note = (id) => db.prepare('SELECT * FROM notes WHERE id = ?').get(id);
const links = () => db.prepare('SELECT COUNT(*) AS n FROM note_runs').get().n;
const ids = (text) => [...text.matchAll(/^- \[([^\]]+)\]/gm)].map((m) => m[1]).sort();
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// ---- Drive the server -------------------------------------------------------------

/** Run `calls` ([label, tool, args]) in order in one server process; label → { text, isError }. */
function drive(calls) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [SERVER], {
      env: { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: PROJECT },
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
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

try {
  const out = await drive([
    ['delete', 'notes_delete', { id: 'n-gone' }],
    ['delete-again', 'notes_delete', { ids: ['n-gone', 'nope'] }],
    ['list', 'notes_list', { scope: 'all' }],
    ['search', 'notes_search', { query: 'note', scope: 'all' }],
    ['read', 'notes_read', { id: 'n-gone' }],
    ['append', 'notes_append', { id: 'n-gone', text: 'more' }],
    ['update', 'notes_update', { id: 'n-gone', title: 'Renamed' }],
    ['fields', 'notes_update', { id: 'n-gone', status: 'todo' }],
    ['set-project', 'notes_set_project', { id: 'n-gone', scope: 'global' }],
    ['reorder', 'notes_reorder', { ids: ['n-gone'] }],
    ['reorder-live', 'notes_reorder', { ids: ['n-two'] }],
  ]);

  const gone = note('n-gone');
  check(out.delete.text === 'Moved 1/1 note(s) to the Trash.', `notes_delete: reply says Trash (${out.delete.text})`);
  check(!!gone, 'notes_delete: the row stays');
  check(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?\+00:00$/.test(gone?.deleted_at ?? ''), 'notes_delete: deleted_at is RFC 3339 like the app');
  check(links() === 1, 'notes_delete: the session link stays for a restore');
  check(out['delete-again'].text === 'Moved 0/2 note(s) to the Trash.', 'notes_delete: one in the Trash or unknown is not counted');

  check(same(ids(out.list.text), ['n-keep', 'n-two']), 'notes_list: a note in the Trash is not listed');
  check(same(ids(out.search.text), ['n-keep', 'n-two']), 'notes_search: a note in the Trash is not found');
  check(out.read.text === 'Note not found: n-gone', 'notes_read: a note in the Trash is not found');

  for (const label of ['append', 'update', 'fields', 'set-project']) {
    check(out[label].isError && /note not found/i.test(out[label].text), `notes ${label}: a note in the Trash is not found`);
  }
  check(out.reorder.isError && out.reorder.text.includes('unknown notes id(s): n-gone'), 'notes_reorder: a note in the Trash is unknown');
  check(out['reorder-live'].text === 'Reordered 2 note(s).', 'notes_reorder: only live notes are renumbered');

  const after = note('n-gone');
  check(
    after.title === 'Gone note' && after.content === 'body' && after.status === null &&
      after.project_id === PROJECT && after.position === 1 && after.deleted_at === gone.deleted_at,
    'refused calls left the note in the Trash untouched',
  );
} finally {
  db.close();
  rmSync(appData, { recursive: true, force: true });
}

if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
