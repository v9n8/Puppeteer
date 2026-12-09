// Byte budget for the Puppeteer MCP tool list: every tool schema goes into every
// request of every session. The number is `puppeteer_mcp_tools_bytes` in
// src-tauri/src/runs/agent_context_budget.json (the Rust test there checks the
// prompt parts); red only when the list measures more than that.
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';

const HERE = dirname(fileURLToPath(import.meta.url));
const SERVER = join(HERE, 'index.mjs');
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');
const BUDGET_PATH = 'src-tauri/src/runs/agent_context_budget.json';
const KEY = 'puppeteer_mcp_tools_bytes';

const budgetFile = join(HERE, '..', BUDGET_PATH);
const budget = JSON.parse(readFileSync(budgetFile, 'utf8'))[KEY];
if (!Number.isInteger(budget) || budget <= 0) {
  console.error(`${KEY}: missing or not a positive integer in ${BUDGET_PATH}`);
  process.exit(1);
}

// A throwaway DB from every migration, so the server starts as in the app.
const appData = mkdtempSync(join(tmpdir(), 'puppeteer-context-budget-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.prepare("INSERT INTO projects (id, name, path, created_at) VALUES ('proj-1', 'proj', '/tmp/proj-1', '2026-01-01T00:00:00Z')").run();
db.close();

// Every group on: a run that disables none gets the full list.
const env = { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: 'proj-1' };
delete env.PUPPETEER_MCP_DISABLED_GROUPS;

const tools = await new Promise((resolve, reject) => {
  const child = spawn(process.execPath, [SERVER], { env, stdio: ['pipe', 'pipe', 'pipe'] });
  let out = '';
  child.stdout.on('data', (d) => (out += d));
  child.on('error', reject);
  child.on('close', () => {
    const frames = out.split('\n').filter((l) => l.trim()).map((l) => JSON.parse(l));
    const reply = frames.find((m) => m.id === 2);
    if (reply?.result?.tools) resolve(reply.result.tools);
    else reject(new Error(`no tools/list reply: ${out.slice(0, 300)}`));
  });
  child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'test', version: '0' } } })}\n`);
  child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} })}\n`);
  child.stdin.end();
}).finally(() => rmSync(appData, { recursive: true, force: true }));

const measured = Buffer.byteLength(JSON.stringify(tools));
console.log(`${tools.length} tools, ${measured} B (budget ${budget} B)`);
if (measured > budget) {
  console.error(`${KEY}: measured ${measured} B > budget ${budget} B — lower the tool schemas or raise the number in ${BUDGET_PATH}`);
  process.exit(1);
}
