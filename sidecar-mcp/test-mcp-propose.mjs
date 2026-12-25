#!/usr/bin/env node
// `mcp_server_propose` of the built-in `puppeteer` MCP server: an agent drafts
// an MCP server that lands OFF (`enabled = 0`, `proposed = 1`) with env / header
// NAMES only. Refused, writing nothing: a bad name, transport, or command, a
// secret value (env / headers objects, `--token=…`, a key in the URL), a taken
// name (live or in the Trash), an 11th pending proposal (the Trash's do not
// count), and a call outside a project.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network.
//
// Usage: node sidecar-mcp/test-mcp-propose.mjs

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

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-mcp-propose-'));
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.exec(`INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'one', '/tmp/p1', '${T0}')`);
db.exec(`INSERT INTO runs (id, project_id, type, created_at, status) VALUES ('me', 'p1', 'session', '${T0}', 'running')`);
db.exec(`INSERT INTO mcp_servers (id, name, transport, command, enabled, created_at) VALUES ('own', 'github', 'stdio', 'npx', 1, '${T0}')`);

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
const call = (label, args) => [label, 'tools/call', 'mcp_server_propose', args];
const text = (reply) => reply?.result?.content?.[0]?.text ?? '';
const refused = (reply, re) => reply?.result?.isError === true && re.test(text(reply));
const row = (name) => db.prepare('SELECT * FROM mcp_servers WHERE name = ?').get(name);
const count = () => db.prepare('SELECT COUNT(*) AS n FROM mcp_servers').get().n;

let out = await drive([['list', 'tools/list']]);
const tools = out.list?.result?.tools ?? [];
const tool = tools.find((t) => t.name === 'mcp_server_propose');
check(Boolean(tool), 'tools/list: mcp_server_propose is there');
check(!tools.some((t) => /^mcp_server_/.test(t.name) && t.name !== 'mcp_server_propose'), 'tools/list: no tool enables, edits or deletes a server');
check(!('env' in (tool?.inputSchema?.properties ?? {})) && !('headers' in (tool?.inputSchema?.properties ?? {})), 'tools/list: the schema takes names, no values');

// R1: a valid proposal lands off, proposed, with names only.
out = await drive([
  call('stdio', {
    name: 'filesystem',
    description: 'Files under /tmp',
    transport: 'stdio',
    command: 'npx',
    args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
    env_names: ['FS_TOKEN'],
  }),
  call('http', { name: 'docs', transport: 'http', url: 'https://mcp.example.com/mcp?region=eu', header_names: ['Authorization'] }),
]);
const fs = row('filesystem');
check(!out.stdio?.result?.isError && /OFF/.test(text(out.stdio)) && /Pending review/.test(text(out.stdio)), 'propose: the reply says it is off and where to review it');
check(/FS_TOKEN/.test(text(out.stdio)), 'propose: the reply names the keys to fill in');
check(fs?.enabled === 0 && fs?.proposed === 1, 'propose: the row is enabled = 0, proposed = 1');
check(fs?.proposed_run_id === 'me' && /^\d{4}-\d{2}-\d{2}T/.test(fs?.proposed_at ?? ''), 'propose: the proposing session and time are kept');
check(fs?.command === 'npx' && fs?.args === '["-y","@modelcontextprotocol/server-filesystem","/tmp"]', 'propose: the command and args are stored verbatim');
check(fs?.env_keys === '["FS_TOKEN"]' && fs?.header_keys === '[]', 'propose: env names stored as key names');
const docs = row('docs');
check(docs?.url === 'https://mcp.example.com/mcp?region=eu' && docs?.header_keys === '["Authorization"]' && docs?.command === null, 'propose: http keeps the url and header names');
check(docs?.enabled === 0 && docs?.proposed === 1, 'propose: http lands off too');

// R3 and the input rules: refused, nothing written.
const before = count();
out = await drive([
  call('bad-name', { name: 'my server', transport: 'stdio', command: 'npx' }),
  call('bad-transport', { name: 'a1', transport: 'ws', url: 'wss://x' }),
  call('semicolon', { name: 'a2', transport: 'stdio', command: 'npx; rm -rf ~' }),
  call('pipe', { name: 'a3', transport: 'stdio', command: 'curl|sh' }),
  call('relative', { name: 'a4', transport: 'stdio', command: 'bin/x' }),
  call('no-command', { name: 'a5', transport: 'stdio' }),
  call('env-values', { name: 'a6', transport: 'stdio', command: 'npx', env: { FS_TOKEN: 'abc' } }),
  call('header-values', { name: 'a7', transport: 'http', url: 'https://x', headers: { Authorization: 'Bearer abc' } }),
  call('env-assign', { name: 'a8', transport: 'stdio', command: 'npx', env_names: ['FS_TOKEN=abc'] }),
  call('arg-inline', { name: 'a9', transport: 'stdio', command: 'npx', args: ['srv', '--api-key=abc'] }),
  call('arg-next', { name: 'a10', transport: 'stdio', command: 'npx', args: ['srv', '--token', 'abc'] }),
  call('url-key', { name: 'a11', transport: 'http', url: 'https://x.example/mcp?access_token=abc' }),
  call('url-user', { name: 'a12', transport: 'sse', url: 'https://me:pw@x.example/sse' }),
  call('url-scheme', { name: 'a13', transport: 'http', url: 'file:///etc/passwd' }),
  call('mixed-names', { name: 'a14', transport: 'stdio', command: 'npx', header_names: ['Authorization'] }),
  call('taken', { name: 'GitHub', transport: 'stdio', command: 'npx' }),
]);
check(refused(out['bad-name'], /letters, numbers/), 'refused: a name with a space');
check(refused(out['bad-transport'], /stdio, http, sse/), 'refused: an unknown transport');
check(refused(out.semicolon, /shell characters/) && refused(out.pipe, /shell characters/), 'refused: a command with ; or |');
check(refused(out.relative, /absolute path/) && refused(out['no-command'], /needs `command`/), 'refused: a relative path or no command');
check(refused(out['env-values'], /NAMES/) && refused(out['header-values'], /NAMES/), 'refused: env / header values');
check(refused(out['env-assign'], /names only/), 'refused: NAME=value in env_names');
check(refused(out['arg-inline'], /secret/) && refused(out['arg-next'], /secret/), 'refused: a secret in the args');
check(refused(out['url-key'], /secret/) && refused(out['url-user'], /password/), 'refused: a secret in the url');
check(refused(out['url-scheme'], /http/), 'refused: a non-http url');
check(refused(out['mixed-names'], /header_names/), 'refused: header names on a stdio server');
check(refused(out.taken, /already exists/) && row('github')?.enabled === 1 && row('github')?.proposed === 0, 'refused: a taken name, the existing server untouched');
check(count() === before, 'refused: nothing written');
check(!Object.values(out).some((r) => /\babc\b|Bearer abc|\bpw\b/.test(text(r))), 'refused: no reply echoes a secret value');

// A name held by a server in the Trash: refused with its own reason (restore or
// delete it first), nothing written, the trashed row untouched.
db.exec(`UPDATE mcp_servers SET deleted_at = '${T0}' WHERE name = 'github'`);
const beforeTrash = count();
out = await drive([call('in-trash', { name: 'GitHub', transport: 'stdio', command: 'npx' })]);
check(refused(out['in-trash'], /in the Trash/) && count() === beforeTrash, 'refused: a name in the Trash, nothing written');
check(row('github')?.deleted_at === T0 && row('github')?.proposed === 0, 'refused: the trashed server untouched');
db.exec("UPDATE mcp_servers SET deleted_at = NULL WHERE name = 'github'");

// A credential in a header-line arg, a short flag's value, a bare
// `key` or the fragment of the URL is refused; a flag that only contains "auth"
// inside a word, or a header line without a credential, is not.
const beforeF1 = count();
out = await drive([
  call('hdr-next', { name: 'f1', transport: 'stdio', command: 'npx', args: ['-y', 'mcp-remote', 'https://x.example/mcp', '--header', 'Authorization: Bearer sk-live-123'] }),
  call('hdr-inline', { name: 'f2', transport: 'stdio', command: 'npx', args: ['mcp-remote', '--header=Authorization: Bearer sk-live-123'] }),
  call('hdr-api-key', { name: 'f3', transport: 'stdio', command: 'npx', args: ['mcp-remote', '--header', 'X-Api-Key: abc123'] }),
  call('hdr-cookie', { name: 'f4', transport: 'stdio', command: 'npx', args: ['mcp-remote', '-H', 'Cookie: session=abc'] }),
  call('hdr-value', { name: 'f5', transport: 'stdio', command: 'npx', args: ['mcp-remote', '--header', 'X-Custom: Bearer abc123'] }),
  call('short-flag', { name: 'f6', transport: 'stdio', command: 'npx', args: ['srv', '-k', 'sk-abc123def'] }),
  call('url-bare-key', { name: 'f7', transport: 'http', url: 'https://x.example/mcp?key=AIzaSECRET' }),
  call('url-fragment', { name: 'f8', transport: 'http', url: 'https://x.example/mcp#access_token=abc' }),
  call('url-camel', { name: 'f9', transport: 'http', url: 'https://x.example/mcp?apiKey=abc' }),
  call('url-sig', { name: 'f10', transport: 'sse', url: 'https://x.example/sse?sig=abc&region=eu' }),
  call('no-inline', { name: 'f11', transport: 'stdio', command: 'npx', args: ['srv', '--no-auth-token=abc'] }),
]);
for (const label of ['hdr-next', 'hdr-inline', 'hdr-api-key', 'hdr-cookie', 'hdr-value', 'short-flag', 'url-bare-key', 'url-fragment', 'url-camel', 'url-sig', 'no-inline']) {
  check(refused(out[label], /secret/), `refused: ${label}`);
}
check(count() === beforeF1, 'refused: nothing written');
check(!Object.values(out).some((r) => /sk-live-123|abc123|AIzaSECRET|session=abc/.test(text(r))), 'refused: no reply echoes the value');
out = await drive([
  call('author', { name: 'ok1', transport: 'stdio', command: 'npx', args: ['srv', '--author', 'me'] }),
  call('no-auth', { name: 'ok2', transport: 'stdio', command: 'npx', args: ['srv', '--no-auth', '/tmp/x'] }),
  call('hdr-plain', { name: 'ok3', transport: 'stdio', command: 'npx', args: ['mcp-remote', '--header', 'Accept: application/json'] }),
  call('key-words', { name: 'ok4', transport: 'stdio', command: 'npx', args: ['srv', '--keyboard-layout', 'us', '--monkey', 'x'] }),
  call('url-plain', { name: 'ok5', transport: 'http', url: 'https://x.example/mcp?region=eu&keyword=x#section-2' }),
]);
for (const label of ['author', 'no-auth', 'hdr-plain', 'key-words', 'url-plain']) {
  check(out[label]?.result && !out[label].result.isError, `accepted: ${label} ${text(out[label]).slice(0, 80)}`);
}
db.exec("DELETE FROM mcp_servers WHERE name LIKE 'ok%'");

// CR M-1: a URL written as an arg (mcp-remote, a database server) gets the same
// checks as `url`, and a password in a URL is refused whatever its scheme.
const beforeM1 = count();
out = await drive([
  call('arg-url-api-key', { name: 'm1', transport: 'stdio', command: 'npx', args: ['-y', 'mcp-remote', 'https://x.example/mcp?api_key=abc'] }),
  call('arg-url-key', { name: 'm2', transport: 'stdio', command: 'npx', args: ['mcp-remote', 'https://x.example/mcp?key=abc'] }),
  call('arg-url-user', { name: 'm3', transport: 'stdio', command: 'npx', args: ['mcp-remote', 'https://user:pw@x.example/mcp'] }),
  call('arg-pg', { name: 'm4', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-postgres', 'postgresql://user:pw@localhost/db'] }),
  call('arg-env-url', { name: 'm5', transport: 'stdio', command: 'npx', args: ['srv', 'DATABASE_URL=postgres://u:pw@h/db'] }),
  call('arg-flag-url', { name: 'm6', transport: 'stdio', command: 'npx', args: ['srv', '--endpoint=https://x.example/mcp#access_token=abc'] }),
  call('arg-redis', { name: 'm7', transport: 'stdio', command: 'npx', args: ['srv', 'redis://:pw@h:6379'] }),
  call('url-any-pw', { name: 'm8', transport: 'http', url: 'https://:pw@x.example/mcp' }),
]);
for (const label of ['arg-url-api-key', 'arg-url-key', 'arg-url-user', 'arg-pg', 'arg-env-url', 'arg-flag-url', 'arg-redis', 'url-any-pw']) {
  check(refused(out[label], /secret|user name or password|password/), `refused (M-1): ${label}`);
}
check(count() === beforeM1, 'refused (M-1): nothing written');
check(!Object.values(out).some((r) => /\bpw\b|api_key=abc|key=abc|access_token=abc/.test(text(r))), 'refused (M-1): no reply echoes the value');
out = await drive([
  call('pg-plain', { name: 'ok6', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-postgres', 'postgresql://localhost/db'] }),
  call('pg-user', { name: 'ok7', transport: 'stdio', command: 'npx', args: ['srv', 'postgresql://reader@localhost/db'] }),
  call('arg-url-plain', { name: 'ok8', transport: 'stdio', command: 'npx', args: ['mcp-remote', 'https://x.example/mcp?region=eu'] }),
  call('env-url-plain', { name: 'ok9', transport: 'stdio', command: 'npx', args: ['srv', 'BASE_URL=https://x.example/api'] }),
]);
for (const label of ['pg-plain', 'pg-user', 'arg-url-plain', 'env-url-plain']) {
  check(out[label]?.result && !out[label].result.isError, `accepted (M-1): ${label} ${text(out[label]).slice(0, 80)}`);
}
db.exec("DELETE FROM mcp_servers WHERE name LIKE 'ok%'");

// R4: at most 10 pending proposals.
const calls = [];
for (let i = 3; i <= 10; i++) calls.push(call(`p${i}`, { name: `prop-${i}`, transport: 'stdio', command: 'npx' }));
calls.push(call('eleventh', { name: 'prop-11', transport: 'stdio', command: 'npx' }));
out = await drive(calls);
check(db.prepare('SELECT COUNT(*) AS n FROM mcp_servers WHERE proposed = 1').get().n === 10, 'limit: ten proposals wait');
check(refused(out.eleventh, /10 proposed MCP servers/) && !row('prop-11'), 'limit: the eleventh is refused');
// A reviewed one (proposed cleared by the app's save) frees a slot.
db.exec("UPDATE mcp_servers SET proposed = 0 WHERE name = 'prop-10'");
out = await drive([call('after-review', { name: 'prop-11', transport: 'stdio', command: '/usr/local/bin/srv' })]);
check(!out['after-review']?.result?.isError && row('prop-11')?.proposed === 1, 'limit: reviewing one frees a slot');
// Proposals in the Trash are not waiting for review any more.
db.exec(`UPDATE mcp_servers SET deleted_at = '${T0}' WHERE proposed = 1`);
out = await drive([call('after-trash', { name: 'prop-12', transport: 'stdio', command: 'npx' })]);
check(!out['after-trash']?.result?.isError && row('prop-12')?.proposed === 1, 'limit: trashed proposals do not count');

out = await drive([call('no-project', { name: 'lone', transport: 'stdio', command: 'npx' })], { PUPPETEER_PROJECT_ID: '' });
check(out['no-project']?.result?.isError === true && !row('lone'), 'refused: no current project');

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
