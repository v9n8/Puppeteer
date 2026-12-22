#!/usr/bin/env node
// The read / write list of the built-in `puppeteer` server (lib/tool-access.mjs):
// every tool in tools/list (every group on) is in exactly one set, no set entry is
// a tool that no longer exists, and every name is a bare TOML key (Codex gets one
// `mcp_servers.puppeteer.tools.<name>.approval_mode` per read tool). `initialize`
// carries the write-tool note for Codex's MCP client only.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network.
//
// Usage: node sidecar-mcp/test-tool-access.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { CODEX_WRITE_NOTE, READ_TOOLS, WRITE_TOOLS, serverInstructions, stale, unclassified } from './lib/tool-access.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const SERVER = join(HERE, 'index.mjs');
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

// ---- Pure helpers ----------------------------------------------------------------

check([...READ_TOOLS].every((n) => !WRITE_TOOLS.has(n)), 'no tool is both read and write');
check(
  JSON.stringify(unclassified(['notes_list', 'notes_create', 'fake_unclassified_tool'])) === '["fake_unclassified_tool"]',
  'unclassified: a tool in neither set is reported',
);
check(stale([]).length === READ_TOOLS.size + WRITE_TOOLS.size, 'stale: every entry is stale against an empty list');
check(serverInstructions({ name: 'codex-mcp-client' }).instructions === CODEX_WRITE_NOTE, 'serverInstructions: Codex gets the note');
check(
  Object.keys(serverInstructions({ name: 'claude-code' })).length === 0 &&
    Object.keys(serverInstructions(undefined)).length === 0,
  'serverInstructions: other clients and no clientInfo get nothing',
);
check(/Ask or Bypass/.test(CODEX_WRITE_NOTE) && /approval policy is never/.test(CODEX_WRITE_NOTE), 'note names the way out and quotes Codex\'s refusal');
check(/tell the user that the current mode \(Auto or Plan\) cannot approve/.test(CODEX_WRITE_NOTE), 'note names both modes that decline, not only Auto');

// ---- Fixture -------------------------------------------------------------------

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-tool-access-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.close();

// ---- Drive the server -------------------------------------------------------------

// Sends `requests` ([method, params]) with ids 1..n; resolves to the replies by id.
function rpc(requests) {
  return new Promise((resolve, reject) => {
    const env = { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: 'proj-1' };
    delete env.PUPPETEER_MCP_DISABLED_GROUPS; // every group on: the full list
    const child = spawn(process.execPath, [SERVER], { env, stdio: ['pipe', 'pipe', 'pipe'] });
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

try {
  const [codexInit, claudeInit, bareInit, list] = await rpc([
    ['initialize', { protocolVersion: '2025-06-18', clientInfo: { name: 'codex-mcp-client', title: 'Codex', version: '0.179.0' } }],
    ['initialize', { protocolVersion: '2025-06-18', clientInfo: { name: 'claude-code', version: '2' } }],
    ['initialize', { protocolVersion: '2025-06-18' }],
    ['tools/list', {}],
  ]);
  const names = list.result.tools.map((t) => t.name);
  check(names.length > 0, `tools/list lists the tools (${names.length})`);
  const missing = unclassified(names);
  check(missing.length === 0, `every tool is classified read or write${missing.length ? ` — unclassified: ${missing.join(', ')}` : ''}`);
  const gone = stale(names);
  check(gone.length === 0, `every classified tool exists${gone.length ? ` — not in tools/list: ${gone.join(', ')}` : ''}`);
  const bad = names.filter((n) => !/^[A-Za-z0-9_-]+$/.test(n));
  check(bad.length === 0, `every tool name is a bare TOML key${bad.length ? ` — ${bad.join(', ')}` : ''}`);
  check(
    JSON.stringify(unclassified([...names, 'fake_unclassified_tool'])) === '["fake_unclassified_tool"]',
    'a new tool missing from both sets turns this test red',
  );
  check(codexInit.result.instructions === CODEX_WRITE_NOTE, 'initialize from Codex carries the write-tool note');
  check(codexInit.result.serverInfo?.name === 'puppeteer', 'initialize from Codex keeps the server info');
  check(!('instructions' in claudeInit.result), 'initialize from Claude has no instructions');
  check(!('instructions' in bareInit.result), 'initialize without clientInfo has no instructions');
} finally {
  rmSync(appData, { recursive: true, force: true });
}

if (failures.length) {
  process.stdout.write(`\n${failures.length} failed\n`);
  process.exit(1);
}
process.stdout.write('\nall passed\n');
