#!/usr/bin/env node
// `vps_list` / `vps_run` of the built-in `puppeteer` MCP server never see a
// server in the Trash (`servers.deleted_at`): it is not listed, and running a
// command on it answers "not found" before any ssh.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network: `vps_run` is only called on the trashed server.
//
// Usage: node sidecar-mcp/test-vps-servers.mjs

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

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-vps-servers-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.prepare("INSERT INTO projects (id, name, path, created_at) VALUES (?, 'proj', '/tmp/proj-1', ?)").run(PROJECT, T0);
const addServer = db.prepare(
  `INSERT INTO servers (id, label, host, port, username, auth_method, created_at, deleted_at)
   VALUES (?, ?, ?, 22, 'root', 'agent', ?, ?)`,
);
addServer.run('live-1', 'live', 'live.example.invalid', T0, null);
addServer.run('gone-1', 'gone', 'gone.example.invalid', T0, T0);
const link = db.prepare("INSERT INTO project_servers (project_id, server_id, role, created_at) VALUES (?, ?, 'production', ?)");
link.run(PROJECT, 'live-1', T0);
link.run(PROJECT, 'gone-1', T0);

// ---- Drive the server -------------------------------------------------------------

function drive(calls) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [SERVER], {
      env: { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: PROJECT, PUPPETEER_MCP_DISABLED_GROUPS: '' },
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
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

const out = await drive([
  ['project', 'vps_list', {}],
  ['all', 'vps_list', { scope: 'all' }],
  ['run', 'vps_run', { server_id: 'gone-1', command: 'true' }],
]);
for (const scope of ['project', 'all']) {
  const listed = text(out[scope]);
  check(listed.includes('[live-1]') && !listed.includes('gone-1'), `vps_list ${scope}: only the live server`);
}
check(text(out.run) === 'Server not found: gone-1', 'vps_run: a server in the Trash is not found, no ssh');

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
