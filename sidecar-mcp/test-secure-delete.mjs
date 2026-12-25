#!/usr/bin/env node
// The built-in `puppeteer` MCP server's store connection runs with `secure_delete` ON, like the
// app's pool (src-tauri/src/db.rs). The pragma is per connection, so the app's setting does not
// reach the sidecar: note text the sidecar deletes must not stay readable in the database file.
//
// Builds a throwaway DB in WAL mode from every real migration, opens the store on it, deletes a
// note whose content spills into overflow pages, checkpoints, then scans the raw file bytes.
//
// Usage: node sidecar-mcp/test-secure-delete.mjs

import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';

const HERE = dirname(fileURLToPath(import.meta.url));
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');
const PROJECT = 'proj-1';
const T0 = '2026-01-01T00:00:00Z';

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

// ---- Fixture -------------------------------------------------------------------

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-secure-delete-'));
const dbPath = join(appData, 'data.db');
const app = new DatabaseSync(dbPath);
app.exec('PRAGMA journal_mode = WAL');
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  app.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
app.prepare("INSERT INTO projects (id, name, path, created_at) VALUES (?, 'proj', '/tmp/proj-1', ?)").run(PROJECT, T0);
app.close();

// The store reads these when it first opens its handle, so set them before the import.
process.env.PUPPETEER_DB_PATH = dbPath;
process.env.PUPPETEER_PROJECT_ID = PROJECT;
const { db, createNote } = await import('./lib/store.mjs');

try {
  check(Number(db().prepare('PRAGMA secure_delete').get().secure_delete) === 1, 'store connection: secure_delete is ON');

  // > 8 KB of content so the row spills into overflow pages (the case FAST would leave behind).
  const marker = `rv-secret-${Date.now()}-${Math.random().toString(36).slice(2)}`;
  const note = createNote({ title: 'to delete', content: `${marker} `.repeat(400) });
  // `notes_delete` only moves a note to the Trash now, so delete the row on the store's own
  // connection: the pragma under test is that connection's.
  db().prepare('DELETE FROM notes WHERE id = ?').run(note.id);
  db().exec('PRAGMA wal_checkpoint(TRUNCATE)');

  const leaked = [dbPath, `${dbPath}-wal`].filter((p) => existsSync(p) && readFileSync(p).indexOf(marker) !== -1);
  check(leaked.length === 0, `deleted note text is gone from the file${leaked.length ? ` (found in ${leaked.join(', ')})` : ''}`);
} finally {
  db().close();
  rmSync(appData, { recursive: true, force: true });
}

if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
