#!/usr/bin/env node
// `vps_list` / `vps_run` of the built-in `puppeteer` MCP server only reach the
// live servers linked to the run's Project (`PUPPETEER_PROJECT_ID`): a server of
// another Project or in the Trash (`servers.deleted_at`) is not listed and is
// refused before any ssh, and a run with no Project sees none. A server with
// Production protection is reachable only with the Claude run's gate
// (`PUPPETEER_PROTECTED_SERVERS_GATED`, the ids protected at its start).
//
// Builds a throwaway DB from every real migration, drives `index.mjs` over stdio,
// then calls `vpsRun` in-process with a spy in place of ssh to prove a refused
// call never spawns it, and that ssh's own exit 255 marks the server offline
// while a failed remote command does not. No network.
//
// Usage: node sidecar-mcp/test-vps-servers.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';

const HERE = dirname(fileURLToPath(import.meta.url));
const SERVER = join(HERE, 'index.mjs');
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');
const PROJECT = 'proj-1';
const OTHER = 'proj-2';
const T0 = '2026-01-01T00:00:00Z';
const NO_PROJECT = "No project for this session: vps_run only runs on servers linked to the session's project.";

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
const addProject = db.prepare('INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, ?)');
addProject.run(PROJECT, 'proj', '/tmp/proj-1', T0);
addProject.run(OTHER, 'other', '/tmp/proj-2', T0);
const addServer = db.prepare(
  `INSERT INTO servers (id, label, host, port, username, auth_method, created_at, deleted_at)
   VALUES (?, ?, ?, 22, 'root', 'agent', ?, ?)`,
);
addServer.run('live-1', 'live', 'live.example.invalid', T0, null);
addServer.run('other-1', 'other', 'other.example.invalid', T0, null);
addServer.run('gone-1', 'gone', 'gone.example.invalid', T0, T0);
addServer.run('shared-1', 'shared', 'shared.example.invalid', T0, null);
addServer.run('prot-1', 'prod', 'prod.example.invalid', T0, null);
addServer.run('late-1', 'late', 'late.example.invalid', T0, null);
db.prepare("UPDATE servers SET protected = 1 WHERE id IN ('prot-1', 'late-1')").run();
db.prepare("UPDATE servers SET private_key_path = '/tmp/key-path-marker' WHERE id = 'live-1'").run();
const link = db.prepare('INSERT INTO project_servers (project_id, server_id, role, created_at) VALUES (?, ?, ?, ?)');
link.run(PROJECT, 'live-1', 'production', T0);
link.run(PROJECT, 'live-1', 'staging', T0);
link.run(OTHER, 'other-1', 'production', T0);
link.run(PROJECT, 'gone-1', 'production', T0);
link.run(PROJECT, 'shared-1', 'staging', T0);
link.run(OTHER, 'shared-1', 'production', T0);
link.run(PROJECT, 'prot-1', 'production', T0);
link.run(PROJECT, 'late-1', 'production', T0);
db.close();

// ---- Drive the server -------------------------------------------------------------

/** `calls` are `[label, method, params]`; `projectId` null runs with the variable unset. */
function drive(calls, projectId = PROJECT, extraEnv = {}) {
  const env = { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_MCP_DISABLED_GROUPS: '' };
  delete env.PUPPETEER_PROTECTED_SERVERS_GATED; // a Codex run unless the case gives one
  Object.assign(env, extraEnv);
  if (projectId === null) delete env.PUPPETEER_PROJECT_ID;
  else env.PUPPETEER_PROJECT_ID = projectId;
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [SERVER], { env, stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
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
    calls.forEach(([, method, params], i) =>
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: i + 1, method, params })}\n`),
    );
    child.stdin.end();
  });
}
const call = (label, name, args) => [label, 'tools/call', { name, arguments: args }];
const text = (reply) => reply?.result?.content?.[0]?.text ?? '';
// A refusal is a tool error (`isError`) whose text is the thrown message.
const refusedWith = (reply, message) => reply?.result?.isError === true && text(reply) === `Error: ${message}`;
const GATE = 'PUPPETEER_PROTECTED_SERVERS_GATED';
const LATE = 'Server late got Production protection after this session started. Start a new session to run commands on it.';

const out = await drive([
  ['tools', 'tools/list', {}],
  call('list', 'vps_list', {}),
  call('listAll', 'vps_list', { scope: 'all' }),
  call('listNum', 'vps_list', { scope: 123 }),
  call('runOther', 'vps_run', { server_id: 'other-1', command: 'true' }),
  call('runGone', 'vps_run', { server_id: 'gone-1', command: 'true' }),
  call('runObject', 'vps_run', { server_id: { id: 'live-1' }, command: 'true' }),
  call('runNoCommand', 'vps_run', { server_id: 'live-1' }),
  call('runProt', 'vps_run', { server_id: 'prot-1', command: 'true' }),
]);
const listed = text(out.list);
const lines = listed.split('\n');
check(lines.filter((l) => l.includes('[live-1]')).length === 1, 'vps_list: a server linked under two roles is one line');
check(!listed.includes('role='), 'vps_list: no deployment role');
check(
  lines.length === 2 && lines.filter((l) => l.includes('[shared-1]')).length === 1,
  'vps_list: a server shared with another project is listed once',
);
check(!listed.includes('prot-1') && !listed.includes('protected'), 'vps_list: no gate (Codex), no protected server');
check(!listed.includes('other-1'), "vps_list: another project's server is not listed");
check(!listed.includes('gone-1'), 'vps_list: a server in the Trash is not listed');
check(!listed.includes('key-path-marker'), 'vps_list: no private key path in the reply');
check(text(out.listAll) === listed && text(out.listNum) === listed, 'vps_list: a stray scope argument changes nothing');
check(refusedWith(out.runObject, 'server_id is required: pass a server id from vps_list.'), 'vps_run: a non-string server_id is a tool error, no crash');
check(refusedWith(out.runNoCommand, 'command is required: pass the shell command to run.'), 'vps_run: a missing command is a tool error, no crash');
check(refusedWith(out.runOther, 'Server not available to this project: other-1'), "vps_run: another project's server is a tool error");
check(refusedWith(out.runGone, 'Server not available to this project: gone-1'), 'vps_run: a server in the Trash is a tool error');
check(refusedWith(out.runProt, 'Server not available to this project: prot-1'), 'vps_run: no gate (Codex), a protected server is not available');

const gated = await drive([call('list', 'vps_list', {}), call('runLate', 'vps_run', { server_id: 'late-1', command: 'true' })], PROJECT, { [GATE]: '["prot-1"]' });
const gatedLines = text(gated.list).split('\n');
check(
  gatedLines.some((l) => l.startsWith('- [prot-1] prod — root@prod.example.invalid:22 · agent') && l.endsWith(' · protected')),
  'vps_list: with the gate, a protected server is listed and marked',
);
check(gatedLines.find((l) => l.includes('[live-1]'))?.endsWith(' · protected') === false, 'vps_list: an unprotected server is not marked');
check(!text(gated.list).includes('role='), 'vps_list: no deployment role with the gate either');
check(refusedWith(gated.runLate, LATE), 'vps_run: protected after the run started, refused with how to go on');

const tools = Object.fromEntries((out.tools?.result?.tools ?? []).map((t) => [t.name, t]));
check(
  tools.vps_list && Object.keys(tools.vps_list.inputSchema?.properties ?? {}).length === 0,
  'tools/list: vps_list takes no scope argument',
);
check(/project/.test(tools.vps_list?.description ?? ''), 'tools/list: vps_list says it lists the project servers');
check(/`protected`/.test(tools.vps_list?.description ?? '') && !/role/.test(tools.vps_list?.description ?? ''), 'tools/list: vps_list explains the protected mark');
check(/linked to this session's project/.test(tools.vps_run?.description ?? ''), 'tools/list: vps_run says it only runs on the project servers');

const none = await drive([call('list', 'vps_list', {}), call('run', 'vps_run', { server_id: 'live-1', command: 'true' })], null);
check(text(none.list) === 'No managed servers for this project.', 'no project: vps_list lists nothing');
check(refusedWith(none.run, NO_PROJECT), 'no project: vps_run is a tool error');
const empty = await drive([call('list', 'vps_list', {}), call('run', 'vps_run', { server_id: 'live-1', command: 'true' })], '');
check(text(empty.list) === 'No managed servers for this project.' && refusedWith(empty.run, NO_PROJECT), 'empty project id: same as no project');
const unknown = await drive([call('list', 'vps_list', {}), call('run', 'vps_run', { server_id: 'live-1', command: 'true' })], 'proj-x');
check(
  text(unknown.list) === 'No managed servers for this project.' && refusedWith(unknown.run, 'Server not available to this project: live-1'),
  'unknown project id: lists nothing, run refused',
);

// ---- No ssh for a refused call (in-process, spy in place of runOnServer) ------------

// The store opens its handle on first use from these, so set them before the import.
process.env.PUPPETEER_DB_PATH = dbPath;
process.env.PUPPETEER_PROJECT_ID = PROJECT;
const { db: storeDb } = await import('./lib/store.mjs');
const { noteRunExit, vpsRun } = await import('./lib/vps.mjs');
const { runOnServer, runConfigAlias, sshArgs } = await import('./lib/ssh.mjs');

/** Calls `vpsRun` under `projectId` (null = unset) with a spy in place of ssh; a refusal is its thrown message. */
const spyRun = (args, projectId = PROJECT) => {
  const seen = [];
  const run = (server, command, opts) => {
    seen.push({ server, command, opts });
    return { ok: true, output: 'up' };
  };
  if (projectId === null) delete process.env.PUPPETEER_PROJECT_ID;
  else process.env.PUPPETEER_PROJECT_ID = projectId;
  try {
    return { reply: vpsRun({ command: 'uptime', ...args }, { run }), refused: null, seen };
  } catch (e) {
    return { reply: null, refused: e.message, seen };
  }
};
const NOT_AVAILABLE = /^Server not available to this project: /;

try {
  const serverCount = () => storeDb().prepare('SELECT COUNT(*) AS n FROM servers').get().n;
  const before = serverCount();
  const odd = ['other-1', 'gone-1', 'missing-1', "x' OR '1'='1", "live-1' --", '%', 'live-1; DROP TABLE servers', 'LIVE-1', ' live-1', 'live-1 '];
  for (const id of odd) {
    const { refused, seen } = spyRun({ server_id: id });
    check(seen.length === 0 && refused === `Server not available to this project: ${id}`, `spy: ${JSON.stringify(id)} is refused, no ssh`);
  }
  check(serverCount() === before, 'spy: injection-looking ids leave the servers table intact');
  for (const id of [undefined, null, '', '   ', 1, true, ['live-1'], { id: 'live-1' }]) {
    const { refused, seen } = spyRun({ server_id: id });
    check(seen.length === 0 && /^server_id is required/.test(refused ?? ''), `spy: server_id ${JSON.stringify(id) ?? 'missing'} is refused, no ssh`);
  }
  for (const command of [undefined, '', '  ', 42, ['ls']]) {
    const { refused, seen } = spyRun({ server_id: 'live-1', command });
    check(seen.length === 0 && /^command is required/.test(refused ?? ''), `spy: command ${JSON.stringify(command) ?? 'missing'} is refused, no ssh`);
  }
  for (const projectId of [null, '']) {
    const { refused, seen } = spyRun({ server_id: 'live-1' }, projectId);
    check(seen.length === 0 && refused === NO_PROJECT, `spy: project id ${JSON.stringify(projectId)}, no ssh`);
  }

  const ok = spyRun({ server_id: 'live-1' });
  check(
    ok.seen.length === 1 && ok.seen[0].server.id === 'live-1' && ok.seen[0].command === 'uptime' &&
      ok.seen[0].opts.timeoutMs === 30000 && ok.reply === '✓ live (live.example.invalid)\n\nup',
    'spy: a linked live server runs once',
  );
  const clamp = (timeout_ms) => spyRun({ server_id: 'live-1', timeout_ms }).seen[0]?.opts.timeoutMs;
  check(clamp(500) === 1000 && clamp(999999) === 120000 && clamp(5000) === 5000, 'spy: timeout_ms is clamped to 1-120 s');

  // The project is read per call: the same process follows a switch both ways.
  check(spyRun({ server_id: 'other-1' }, OTHER).seen.length === 1, 'spy: switched to the other project, its server runs');
  check(NOT_AVAILABLE.test(spyRun({ server_id: 'other-1' }).refused ?? ''), 'spy: switched back, that server is refused again');
  check(
    spyRun({ server_id: 'shared-1' }).seen.length === 1 && spyRun({ server_id: 'shared-1' }, OTHER).seen.length === 1,
    'spy: a server shared by two projects runs from both',
  );
  check(!(spyRun({ server_id: 'other-1' }).refused ?? 'key-path-marker').includes('key-path-marker'), 'spy: a refusal echoes no server column');

  // Production protection: only with the gate, and only for the ids it lists.
  const gatedRun = (id, gate) => {
    if (gate === undefined) delete process.env[GATE];
    else process.env[GATE] = gate;
    try {
      return spyRun({ server_id: id });
    } finally {
      delete process.env[GATE];
    }
  };
  check(gatedRun('prot-1', '["prot-1"]').seen.length === 1, 'spy: a protected server known at start runs once');
  const UNREADABLE = 'Server prod has Production protection, and this session could not read the list of protected servers. Start a new session to run commands on it.';
  for (const [gate, label, reason] of [
    [undefined, 'no gate', 'Server not available to this project: prot-1'],
    ['', 'empty gate', 'Server not available to this project: prot-1'],
    ['unavailable', 'unreadable gate', UNREADABLE],
    ['{"a":1}', 'not a list', UNREADABLE],
    ['["late-1x"]', 'other ids', 'Server prod got Production protection after this session started. Start a new session to run commands on it.'],
  ]) {
    const r = gatedRun('prot-1', gate);
    check(r.seen.length === 0 && r.refused === reason, `spy: ${label}, a protected server is refused with its reason, no ssh (${r.refused})`);
  }
  const late = gatedRun('late-1', '["prot-1"]');
  check(late.seen.length === 0 && late.refused === LATE, 'spy: protected after the start, refused, no ssh');
  check(gatedRun('live-1', '[]').seen.length === 1, 'spy: the gate leaves an unprotected server alone');

  storeDb().prepare("DELETE FROM project_servers WHERE project_id = ? AND server_id = 'shared-1'").run(PROJECT);
  const unlinked = spyRun({ server_id: 'shared-1' });
  check(unlinked.seen.length === 0 && NOT_AVAILABLE.test(unlinked.refused ?? ''), 'spy: a server unlinked from the project is refused');

  // ---- Exit 255 marks the server offline ------------------------------------------

  const CHECKED = '2026-02-01T00:00:00+00:00';
  const rowOf = (id) => JSON.stringify(storeDb().prepare('SELECT * FROM servers WHERE id = ?').get(id));
  const seed = () =>
    storeDb()
      .prepare("UPDATE servers SET status = 'online', last_checked_at = ?, last_error_code = NULL, last_error_detail = NULL WHERE id IN ('live-1', 'gone-1')")
      .run(CHECKED);
  /** `vpsRun` on live-1 with a stub ssh that exits `exitCode`; the reply or the refusal. */
  const runExit = (exitCode, args = {}) => {
    try {
      return vpsRun({ server_id: 'live-1', command: 'x', ...args }, { run: () => ({ ok: exitCode === 0, output: 'out', exitCode }) });
    } catch (e) {
      return `refused: ${e.message}`;
    }
  };
  process.env.PUPPETEER_PROJECT_ID = PROJECT;
  seed();
  const fresh = rowOf('live-1');
  for (const code of [0, 1, 2, 254, 256, null, undefined, '255']) {
    runExit(code);
    check(rowOf('live-1') === fresh, `exit ${JSON.stringify(code) ?? 'undefined'}: the server row is unchanged`);
  }
  const goneBefore = rowOf('gone-1');
  check(runExit(255, { server_id: 'gone-1' }).startsWith('refused:') && rowOf('gone-1') === goneBefore, 'exit 255: a refused call writes nothing');
  /** The row's target columns as vps_run reads them before ssh. */
  const targetOf = (id) =>
    storeDb().prepare('SELECT id, host, port, username, auth_method, private_key_path FROM servers WHERE id = ?').get(id);
  check(noteRunExit(targetOf('gone-1'), 255) === false && rowOf('gone-1') === goneBefore, 'exit 255: a server in the Trash is left alone');
  check(
    noteRunExit({ ...targetOf('live-1'), id: 'missing-1' }, 255) === false && serverCount() === before,
    'exit 255: an unknown id inserts nothing',
  );

  const reply = runExit(255);
  const marked = storeDb().prepare('SELECT * FROM servers WHERE id = ?').get('live-1');
  check(reply === '✗ live (live.example.invalid)\n\nout', 'exit 255: the command result still comes back');
  check(
    marked.status === 'offline' && marked.last_error_code === 'unknown' && marked.last_error_detail === 'ssh exited 255 during a command',
    'exit 255: the server is marked offline with the generic reason',
  );
  check(marked.last_checked_at !== CHECKED && !Number.isNaN(Date.parse(marked.last_checked_at)), 'exit 255: last_checked_at is now, and parses');
  check(noteRunExit(targetOf('live-1'), 255) === true, 'exit 255: noteRunExit says it marked a live server');
  check(noteRunExit(targetOf('shared-1'), 255) === true, 'exit 255: a server with no key path (NULL) still matches');

  // The server is pointed elsewhere while a long command runs: the old connection's 255
  // must not mark the new target offline.
  seed();
  const before255 = targetOf('live-1');
  for (const [column, value] of [['host', 'new.example.invalid'], ['port', 2222], ['username', 'deploy'], ['auth_method', 'key'], ['private_key_path', null]]) {
    storeDb().prepare(`UPDATE servers SET ${column} = ? WHERE id = 'live-1'`).run(value);
    const retargeted = rowOf('live-1');
    const marked = noteRunExit(before255, 255);
    check(marked === false && rowOf('live-1') === retargeted, `exit 255: ${column} edited meanwhile, the row is untouched`);
    storeDb().prepare(`UPDATE servers SET ${column} = ? WHERE id = 'live-1'`).run(before255[column]);
  }
  const retargetRun = vpsRun({ server_id: 'live-1', command: 'x' }, {
    run: () => {
      storeDb().prepare("UPDATE servers SET host = 'moved.example.invalid' WHERE id = 'live-1'").run();
      return { ok: false, output: 'out', exitCode: 255 };
    },
  });
  const moved = storeDb().prepare('SELECT * FROM servers WHERE id = ?').get('live-1');
  check(
    retargetRun.startsWith('✗ live') && moved.status === 'online' && moved.last_checked_at === CHECKED && moved.last_error_code === null,
    'exit 255: vps_run against a server retargeted during the command leaves the new target as it was',
  );
  storeDb().prepare("UPDATE servers SET host = ? WHERE id = 'live-1'").run(before255.host);

  // A failed write must not turn the command's result into an error.
  seed();
  storeDb().exec("CREATE TRIGGER no_server_update BEFORE UPDATE ON servers BEGIN SELECT RAISE(ABORT, 'locked'); END");
  const realWrite = process.stderr.write;
  const logged = [];
  process.stderr.write = (chunk) => logged.push(String(chunk)) > 0;
  let failedReply;
  try {
    failedReply = runExit(255);
  } finally {
    process.stderr.write = realWrite;
    storeDb().exec('DROP TRIGGER no_server_update');
  }
  check(failedReply === '✗ live (live.example.invalid)\n\nout' && rowOf('live-1') === fresh, 'write fails: the result still comes back, row unchanged');
  check(logged.length === 1 && logged[0].startsWith('vps_run: could not mark server live-1 offline: '), 'write fails: one stderr line says why');

  // ---- runOnServer reports ssh's exit code (stub in place of execFileSync) ----------

  const server = { host: 'h.example.invalid', port: 22, username: 'root', auth_method: 'agent' };
  const execThrowing = (err) => () => {
    throw err;
  };
  const okRun = runOnServer(server, 'uptime', { exec: () => 'up\n' });
  check(okRun.ok === true && okRun.output === 'up' && okRun.exitCode === 0, 'runOnServer: success is exit 0');
  const lost = runOnServer(server, 'uptime', { exec: execThrowing(Object.assign(new Error('x'), { status: 255, stderr: 'Connection closed' })) });
  check(lost.ok === false && lost.exitCode === 255 && lost.output === 'Connection closed', 'runOnServer: ssh failure is exit 255');
  const failed = runOnServer(server, 'false', { exec: execThrowing(Object.assign(new Error('x'), { status: 1, stdout: 'no' })) });
  check(failed.ok === false && failed.exitCode === 1 && failed.output === 'no', "runOnServer: the command's own exit code comes back");
  const slow = runOnServer(server, 'sleep 99', { timeoutMs: 2000, exec: execThrowing(Object.assign(new Error('x'), { code: 'ETIMEDOUT' })) });
  check(slow.ok === false && slow.exitCode === null && slow.output === 'Timed out after 2s', 'runOnServer: a timeout has no exit code');
  const noSsh = runOnServer(server, 'uptime', { exec: execThrowing(Object.assign(new Error('spawn ssh ENOENT'), { code: 'ENOENT' })) });
  check(noSsh.exitCode === null && noSsh.output === 'spawn ssh ENOENT', 'runOnServer: no ssh binary has no exit code');
  const killed = runOnServer(server, 'uptime', { exec: execThrowing(Object.assign(new Error('killed'), { status: null, signal: 'SIGKILL' })) });
  check(killed.exitCode === null, 'runOnServer: a killed ssh has no exit code');

  // ---- runOnServer goes through the run's ssh config Host block, else today's argv ----
  // Every call names `sshConfig`, so a test run inside a Puppeteer run ignores the real one.

  const hostBlock = (alias, host, user, port, extra = '') =>
    `Host ${alias}\n    HostName ${host}\n    User ${user}\n    Port ${port}\n    IdentitiesOnly yes\n` +
    `    StrictHostKeyChecking accept-new\n    BatchMode yes\n${extra}\n`;
  const keyBlock = (alias, host = '203.0.113.6', user = 'root', port = 2222, extra = '') =>
    hostBlock(alias, host, user, port, `    IdentityFile /k/id\n${extra}`);
  const agentServer = { host: '203.0.113.5', port: 22, username: 'deploy', auth_method: 'agent' };
  const keyServer = { host: '203.0.113.6', port: 2222, username: 'root', auth_method: 'key', private_key_path: '/k/id' };
  const runCfg = (name, text) => {
    const path = join(appData, name);
    writeFileSync(path, text);
    return path;
  };
  const cfg = runCfg(
    'run.cfg',
    hostBlock('web', '203.0.113.5', 'deploy', 22, '    IdentityAgent /tmp/user.sock\n') +
      hostBlock('db', '203.0.113.6', 'root', 2222, '    IdentityFile /k/id\n    IdentityAgent /tmp/run.sock\n'),
  );
  const argvOf = (srv, sshConfig) => {
    let seen;
    runOnServer(srv, 'uptime', { sshConfig, exec: (_bin, args) => ((seen = args), '') });
    return seen;
  };
  const viaAlias = (alias, path) => [
    '-F', path, '-o', 'BatchMode=yes', '-o', 'ConnectTimeout=10', '-o', 'StrictHostKeyChecking=accept-new', '--', alias, 'uptime',
  ];
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  check(same(argvOf(agentServer, cfg), viaAlias('web', cfg)), 'run config: an agent server runs as `-F cfg -- web`');
  const keyArgv = argvOf(keyServer, cfg);
  check(
    same(keyArgv, viaAlias('db', cfg)) && !keyArgv.includes('-p') && !keyArgv.includes('-i'),
    'run config: a key server on port 2222 runs as `-F cfg -- db`, no -p / -i / user@host',
  );

  const today = sshArgs(keyServer, 'uptime');
  const realErr = process.stderr.write;
  const errLines = [];
  process.stderr.write = (chunk) => errLines.push(String(chunk)) > 0;
  let missing;
  try {
    missing = argvOf(keyServer, join(appData, 'no-such.cfg'));
  } finally {
    process.stderr.write = realErr;
  }
  check(same(missing, today) && errLines.length === 1 && errLines[0].includes('ENOENT'), 'run config: a missing file keeps today\'s argv and says why');
  const fallbacks = [
    ['no config', ''],
    ['no config (null)', null],
    ['another port', runCfg('port.cfg', keyBlock('db', '203.0.113.6', 'root', 22))],
    ['another user', runCfg('user.cfg', keyBlock('db', '203.0.113.6', 'admin', 2222))],
    ['two matching blocks', runCfg('dup.cfg', keyBlock('db') + keyBlock('db-2'))],
    ['an option-looking alias', runCfg('opt.cfg', keyBlock('-oProxyCommand=x'))],
    ['a pattern-list alias', runCfg('list.cfg', keyBlock('db other'))],
    ['a wildcard block before ours', runCfg('star.cfg', `Host *\n    HostName 198.51.100.1\n\n${keyBlock('db')}`)],
    ['our alias repeated by an earlier block', runCfg('twice.cfg', keyBlock('db', '198.51.100.1') + keyBlock('db'))],
    ['a Match line', runCfg('match.cfg', `Match all\n${keyBlock('db')}`)],
    ['a Match line after a Host', runCfg('match2.cfg', `Host other\nMatch host db\n    HostName 198.51.100.1\n${keyBlock('db')}`)],
    ['an Include line', runCfg('inc.cfg', keyBlock('db', undefined, undefined, undefined, '    Include other.cfg\n'))],
    ['an option before the first Host', runCfg('top.cfg', `ProxyJump x\n${keyBlock('db')}`)],
    ['a repeated HostName', runCfg('rep.cfg', keyBlock('db', undefined, undefined, undefined, '    HostName 198.51.100.1\n'))],
    ['a repeated HostName, wrong one first', runCfg('rep2.cfg', keyBlock('db', '198.51.100.1', undefined, undefined, '    HostName 203.0.113.6\n'))],
    ['a multi-word HostName', runCfg('words.cfg', keyBlock('db', '203.0.113.6 198.51.100.1'))],
    ['`Host=db` in a decoy block', runCfg('eqhost.cfg', `Host decoy\nHost=db\n    HostName 198.51.100.1\n\n${keyBlock('db')}`)],
    ['`HostName= x` before our HostName', runCfg('eqname.cfg', `Host db\n    HostName= 198.51.100.1\n${keyBlock('db').slice('Host db\n'.length)}`)],
    ['`HostName =x` before our HostName', runCfg('eqname2.cfg', `Host db\n    HostName =198.51.100.1\n${keyBlock('db').slice('Host db\n'.length)}`)],
    ['a `Key =value` line in our block', runCfg('eqopt.cfg', keyBlock('db', undefined, undefined, undefined, '    ProxyJump =198.51.100.1\n'))],
    ['another IdentityFile (key edited after the run started)', runCfg('oldkey.cfg', hostBlock('db', '203.0.113.6', 'root', 2222, '    IdentityFile /k/old\n'))],
    ['no IdentityFile for a key server', runCfg('nokey.cfg', hostBlock('db', '203.0.113.6', 'root', 2222))],
    ['two IdentityFile lines', runCfg('twokeys.cfg', keyBlock('db', undefined, undefined, undefined, '    IdentityFile /k/id\n'))],
  ];
  for (const [label, path] of fallbacks) {
    check(same(argvOf(keyServer, path), today), `run config: ${label} keeps today's argv`);
  }

  check(
    runConfigAlias(agentServer, 'host web\n  hostname   203.0.113.5\r\n\tUSER deploy\n  port 22\n') === 'web',
    'runConfigAlias: keys in any case, extra spaces, tabs and CRLF',
  );
  check(runConfigAlias({ ...agentServer, port: undefined }, hostBlock('web', '203.0.113.5', 'deploy', 22)) === 'web', 'runConfigAlias: no port means 22');
  check(runConfigAlias(agentServer, '') === null, 'runConfigAlias: an empty file has no alias');
  check(
    runConfigAlias(agentServer, hostBlock('web', '203.0.113.5', 'deploy', 22, '    IdentityFile /k/id\n')) === null,
    'runConfigAlias: an agent server whose block has an IdentityFile (switched to agent after the run started) has no alias',
  );
  // ssh refuses a multi-word HostName; a host stored with a space never gets an alias.
  check(
    runConfigAlias({ ...agentServer, host: '203.0.113.5 198.51.100.1' }, hostBlock('web', '203.0.113.5 198.51.100.1', 'deploy', 22)) === null,
    'runConfigAlias: a multi-word HostName never matches, even when it equals the stored host',
  );
  const winKey = { ...keyServer, private_key_path: 'C:\\Users\\A B\\.ssh\\id_ed25519' };
  check(
    runConfigAlias(winKey, hostBlock('db', '203.0.113.6', 'root', 2222, '    IdentityFile "C:\\Users\\A B\\.ssh\\id_ed25519"\n')) === 'db',
    'runConfigAlias: a Windows key path with a space matches the quoted form the writer emits',
  );
  check(
    runConfigAlias(winKey, hostBlock('db', '203.0.113.6', 'root', 2222, '    IdentityFile C:\\Users\\A B\\.ssh\\id_ed25519\n')) === null,
    'runConfigAlias: the same path unquoted is not the writer\'s form',
  );
  check(
    runConfigAlias({ ...keyServer, private_key_path: 'C:\\k\\id' }, hostBlock('db', '203.0.113.6', 'root', 2222, '    IdentityFile C:\\k\\id\n')) === 'db',
    'runConfigAlias: a Windows key path without spaces matches as written, backslashes kept',
  );
} finally {
  // Windows cannot remove the temp dir while the store's handle is open.
  storeDb().close();
  rmSync(appData, { recursive: true, force: true });
}

if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
