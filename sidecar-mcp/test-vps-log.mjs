#!/usr/bin/env node
// The `vps_run` command log (table `server_commands`, lib/vps-log.mjs): every call that reached
// ssh writes one row (ok, failed or timed out), the command and output are redacted before they
// are cut (4096 / last 2048 UTF-16 units, never half a character), rows older than 30 days are
// pruned on each write, a refused call writes nothing, and a failed write (a missing table, a
// read-only or locked DB) never changes what the agent gets back.
//
// Builds a throwaway DB from every real migration and calls `vpsRun` in-process with a spy in
// place of ssh; the concurrency check starts child processes of this same file (`--child`).
// No network.
//
// Usage: node sidecar-mcp/test-vps-log.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';

const HERE = dirname(fileURLToPath(import.meta.url));
const SELF = fileURLToPath(import.meta.url);
const MIGRATIONS = join(HERE, '..', 'src-tauri', 'migrations');
const PROJECT = 'proj-1';
const OTHER = 'proj-2';
const T0 = '2026-01-01T00:00:00Z';
const DAY = 86_400_000;

/** A spy in place of ssh: returns `result` and sleeps `ms` so the duration is measurable. */
const spy = (result, ms = 0) => {
  const seen = [];
  const run = (server, command, opts) => {
    seen.push({ server, command, opts });
    if (ms) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
    return result;
  };
  return { run, seen };
};

// ---- Child: one of several processes writing the log at once ----------------------

if (process.argv[2] === '--child') {
  const { vpsRun } = await import('./lib/vps.mjs');
  const { db } = await import('./lib/store.mjs');
  for (let i = 0; i < 20; i++) {
    vpsRun({ server_id: 'live-1', command: `echo ${i}` }, { run: spy({ ok: true, output: `${i}`, exitCode: 0, timedOut: false }).run });
  }
  db().close();
  process.exit(0);
}

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

// ---- Fixture -------------------------------------------------------------------

const migrationFiles = readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort();
const logMigration = readFileSync(join(MIGRATIONS, migrationFiles.find((f) => f.endsWith('_server_commands.sql'))), 'utf8');
const appData = mkdtempSync(join(tmpdir(), 'puppeteer-vps-log-'));
const dbPath = join(appData, 'data.db');
const fixture = new DatabaseSync(dbPath);
// The app keeps data.db in WAL mode (stored in the file).
fixture.exec('PRAGMA journal_mode = WAL');
for (const f of migrationFiles) fixture.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
const addProject = fixture.prepare('INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, ?)');
addProject.run(PROJECT, 'proj', '/tmp/proj-1', T0);
addProject.run(OTHER, 'other', '/tmp/proj-2', T0);
const addServer = fixture.prepare(
  `INSERT INTO servers (id, label, host, port, username, auth_method, created_at) VALUES (?, ?, ?, 22, 'root', 'agent', ?)`,
);
addServer.run('live-1', 'live', 'live.example.invalid', T0);
addServer.run('other-1', 'other', 'other.example.invalid', T0);
const link = fixture.prepare('INSERT INTO project_servers (project_id, server_id, role, created_at) VALUES (?, ?, ?, ?)');
link.run(PROJECT, 'live-1', 'production', T0);
link.run(OTHER, 'other-1', 'production', T0);
fixture.close();

// The store opens its handle on first use from these, so set them before the import.
process.env.PUPPETEER_DB_PATH = dbPath;
process.env.PUPPETEER_PROJECT_ID = PROJECT;
process.env.PUPPETEER_RUN_ID = 'run-1';
const { db: storeDb } = await import('./lib/store.mjs');
const { vpsRun } = await import('./lib/vps.mjs');
const { sshFailure } = await import('./lib/ssh.mjs');
const { COMMAND_MAX, OUTPUT_TAIL_MAX, recordVpsRun, redactCommandText, storedCommand, storedOutput } = await import(
  './lib/vps-log.mjs'
);

const rows = () => storeDb().prepare('SELECT * FROM server_commands ORDER BY created_at, rowid').all();
const count = () => storeDb().prepare('SELECT COUNT(*) AS n FROM server_commands').get().n;
const lastRow = () => storeDb().prepare('SELECT * FROM server_commands ORDER BY rowid DESC LIMIT 1').get() ?? {};

/** Runs `vpsRun`, returning its reply or thrown message and what stderr got meanwhile. */
function runCaptured(args, run) {
  const original = process.stderr.write.bind(process.stderr);
  let stderr = '';
  process.stderr.write = (chunk, ...rest) => {
    stderr += String(chunk);
    return typeof rest.at(-1) === 'function' ? (rest.at(-1)(), true) : true;
  };
  try {
    return { reply: vpsRun(args, { run }), refused: null, stderr };
  } catch (e) {
    return { reply: null, refused: e.message, stderr };
  } finally {
    process.stderr.write = original;
  }
}

try {
  // ---- sshFailure: what the agent sees is unchanged, plus an exit code ---------------

  const timedOut = sshFailure({ code: 'ETIMEDOUT' }, 30000);
  check(
    timedOut.ok === false && timedOut.output === 'Timed out after 30s' && timedOut.exitCode === null && timedOut.timedOut === true,
    'sshFailure: a timeout has no exit code and says so',
  );
  const refused = sshFailure({ status: 255, stdout: '', stderr: 'ssh: connect to host x port 22: Connection refused\n' }, 30000);
  check(
    refused.output === 'ssh: connect to host x port 22: Connection refused' && refused.exitCode === 255 && refused.timedOut === false,
    'sshFailure: a failed command keeps its output and exit status',
  );
  const spawnFailed = sshFailure({ code: 'ENOENT', message: 'spawnSync ssh ENOENT' }, 30000);
  check(
    spawnFailed.output === 'spawnSync ssh ENOENT' && spawnFailed.exitCode === null && spawnFailed.timedOut === false,
    'sshFailure: ssh that could not start has no exit code',
  );
  check(sshFailure({ status: null, signal: 'SIGKILL' }, 1000).exitCode === null, 'sshFailure: a killed ssh has no exit code');
  check(sshFailure({ status: -1073741510 }, 1000).exitCode === -1073741510, 'sshFailure: a negative (Windows) status is kept');

  // ---- Redaction: redactLog plus password flags, generic -p flags kept -----------------

  const masked = [
    ['mysql -pS3cret -e "select 1"', 'mysql -p[redacted] -e "select 1"'],
    ["mysql -p'S3 cret' db", "mysql -p'[redacted]' db"],
    ['mysql -u root -pS3cret db', 'mysql -u root -p[redacted] db'],
    ['/usr/bin/mysqldump -h db -pS3cret shop > a.sql', '/usr/bin/mysqldump -h db -p[redacted] shop > a.sql'],
    ['mariadb -pS3cret', 'mariadb -p[redacted]'],
    ['mariadb-dump -pS3cret x', 'mariadb-dump -p[redacted] x'],
    ['sshpass -pS3cret ssh h', 'sshpass -p[redacted] ssh h'],
    ['sshpass -p S3cret ssh h', 'sshpass -p [redacted] ssh h'],
    ['cd /x && mysql -pS3cret', 'cd /x && mysql -p[redacted]'],
    ['sudo -u root mysql -pS3cret', 'sudo -u root mysql -p[redacted]'],
    ['MYSQL_HOST=db mysql -pS3cret', 'MYSQL_HOST=db mysql -p[redacted]'],
    ['sshpass -f f -p S3cret ssh h', 'sshpass -f f -p [redacted] ssh h'],
    ['ls; mysql -pS3cret | head', 'ls; mysql -p[redacted] | head'],
    ['docker exec -it db mysql -pS3cret', 'docker exec -it db mysql -p[redacted]'],
    ['kubectl exec db -- mysql -pS3cret', 'kubectl exec db -- mysql -p[redacted]'],
    ['ssh h "mysql -pS3cret"', 'ssh h "mysql -p[redacted]"'],
    ["bash -c 'mysql -pS3cret'", "bash -c 'mysql -p[redacted]'"],
    ['xargs mysql -pS3cret', 'xargs mysql -p[redacted]'],
    ['nice mysql -pS3cret', 'nice mysql -p[redacted]'],
    ['mysql -h db -e "x" -pS3cret', 'mysql -h db -e "x" -p[redacted]'],
    ['mysql --host=db -u r -pS3cret db', 'mysql --host=db -u r -p[redacted] db'],
    ['(mysql -pS3cret)', '(mysql -p[redacted])'],
    ['x=$(app --password=hunter2)', 'x=$(app --password=[redacted])'],
    ['echo mysql -pfoo', 'echo mysql -p[redacted]'],
    ['app --password x', 'app --password [redacted]'],
    ['app --password=x', 'app --password=[redacted]'],
    ['app --pass=x', 'app --pass=[redacted]'],
    ['app --passwd x', 'app --passwd [redacted]'],
    ['app --password "x y" --next', 'app --password "[redacted]" --next'],
    ['app --PASSWORD x', 'app --PASSWORD [redacted]'],
    ['app --passphrase x', 'app --passphrase [redacted]'],
    ['app --token abc', 'app --token [redacted]'],
    ['app --secret=abc', 'app --secret=[redacted]'],
    ['app --api-key abc', 'app --api-key [redacted]'],
    ['app --apikey=abc', 'app --apikey=[redacted]'],
    ['DB_PASSWORD=hunter2 ./run', 'DB_PASSWORD=[redacted] ./run'],
    [`echo GITHUB_TOKEN=ghp_${'a'.repeat(36)}`, 'echo GITHUB_TOKEN=[redacted]'],
    ['curl https://user:pass@host/x', 'curl https://[redacted]@host/x'],
    ['curl -H "Authorization: Bearer abcdefghijklmnop" x', 'curl -H "Authorization: Bearer [redacted]" x'],
    ['password=x', 'password=[redacted]'],
    ['db_password=x', 'db_password=[redacted]'],
    ['Password: hunter2', 'Password: [redacted]'],
    ['DB_Passwd=x ./run', 'DB_Passwd=[redacted] ./run'],
    ['MYSQL_PWD=x mysql', 'MYSQL_PWD=[redacted] mysql'],
    ['SSHPASS=x sshpass -e ssh h', 'SSHPASS=[redacted] sshpass -e ssh h'],
    ['user_pass=x', 'user_pass=[redacted]'],
    ['pass=x', 'pass=[redacted]'],
    ['"password": "hunter2",', '"password": "[redacted]",'],
    ['Server=db;Uid=u;Pwd=s3;', 'Server=db;Uid=u;Pwd=[redacted];'],
    ['curl "https://x/a?user=u&password=p&x=1"', 'curl "https://x/a?user=u&password=[redacted]&x=1"'],
    ['curl "https://x/a?access_token=abc&x=1"', 'curl "https://x/a?access_token=[redacted]&x=1"'],
    ['curl https://x/hook?token=abc', 'curl https://x/hook?token=[redacted]'],
    ['api_key=abc', 'api_key=[redacted]'],
    ['curl -H "X-Api-Key: abc123" h', 'curl -H "X-Api-Key: [redacted]" h'],
    ['curl -H "X-Auth-Token: abc" h', 'curl -H "X-Auth-Token: [redacted]" h'],
    ["curl -H 'Authorization: Basic Zm9v' h", "curl -H 'Authorization: Basic [redacted]' h"],
    ['curl -H "authorization: bearer abc" h', 'curl -H "authorization: bearer [redacted]" h'],
    ['curl -H "Authorization: Token ghx" h', 'curl -H "Authorization: Token [redacted]" h'],
    ['Authorization: Bot abc def', 'Authorization: Bot [redacted]'],
    ['authorization: abc def', 'authorization: [redacted]'],
    ['Proxy-Authorization: Basic Zm9v', 'Proxy-Authorization: Basic [redacted]'],
    ['{"authorization":"Basic Zm9v","host":"x"}', '{"authorization":"[redacted]","host":"x"}'],
    ['curl -u user:pass h', 'curl -u user:[redacted] h'],
    ['curl -uuser:pass h', 'curl -uuser:[redacted] h'],
    ['curl -sSu user:pass h', 'curl -sSu user:[redacted] h'],
    ['curl --user user:pass h', 'curl --user user:[redacted] h'],
    ['curl -U proxy:pw h', 'curl -U proxy:[redacted] h'],
    ['/usr/bin/curl -u a:b h', '/usr/bin/curl -u a:[redacted] h'],
    ['curl --user-agent x -u a:b h', 'curl --user-agent x -u a:[redacted] h'],
    ['curl -u user https://h -u a:b h', 'curl -u user https://h -u a:[redacted] h'],
    ['curl -u a:b h -u c:d h', 'curl -u a:[redacted] h -u c:[redacted] h'],
    ["curl -X POST 'https://h/x' -u 'me:p w' -d a", "curl -X POST 'https://h/x' -u 'me:[redacted]' -d a"],
    ['mysql shop -pS3cret', 'mysql shop -p[redacted]'],
    ['mysql -p shop -pX', 'mysql -p shop -p[redacted]'],
    ['mysql -pA -pB', 'mysql -p[redacted] -p[redacted]'],
    ['mysql -p"${PW}S3cret" db', 'mysql -p"[redacted]" db'],
    ['mysql -p"$PW S3cret" db', 'mysql -p"[redacted]" db'],
    ['app --password "$PREFIX-S3cret"', 'app --password "[redacted]"'],
    ['app --password="${A}S3cret"', 'app --password="[redacted]"'],
    ['password="${A}S3cret"', 'password="[redacted]"'],
    ['mysql -pab\\(cd db', 'mysql -p[redacted] db'],
    ['curl -u a:b\\(cd h', 'curl -u a:[redacted] h'],
    ["curl -u 'admin:$ecret' h", "curl -u 'admin:[redacted]' h"],
    ['curl -u "a:${P}S3cret" h', 'curl -u "a:[redacted]" h'],
    ['mysql -p"ab\\" S3cret" db', 'mysql -p"[redacted]" db'],
    ['app --password "ab\\" S3cret" x', 'app --password "[redacted]" x'],
    ['curl -u "a:b\\" c" h', 'curl -u "a:[redacted]" h'],
    ['mysqldump -u root shop users -pS3cret > a.sql', 'mysqldump -u root shop users -p[redacted] > a.sql'],
    ['mysql -e"select 1" -pS3cret', 'mysql -e"select 1" -p[redacted]'],
    ['mysql -u root \\\n  -pS3cret db', 'mysql -u root \\\n  -p[redacted] db'],
    ['mysql -p"S3 cret" db', 'mysql -p"[redacted]" db'],
    ['mysql -p"S3"x db', 'mysql -p[redacted] db'],
    ['mysql -p$PW"x" db', 'mysql -p[redacted] db'],
    ["mysql -p'$PW' db", "mysql -p'[redacted]' db"],
    ['/usr/local/mysql/bin/mysql -pS3cret', '/usr/local/mysql/bin/mysql -p[redacted]'],
    ['tail -----BEGIN OPENSSH PRIVATE KEY-----\nb3Bl', 'tail [redacted private key]'],
    ['wget --http-password=x u', 'wget --http-password=[redacted] u'],
  ];
  for (const [input, expected] of masked) {
    check(redactCommandText(input) === expected, `redact: ${JSON.stringify(input)} -> ${JSON.stringify(redactCommandText(input))}`);
  }
  const kept = [
    'mkdir -p /srv/x',
    'ssh -p 22 h',
    'ssh -p22 host',
    'ls -la',
    'cp -pr a b',
    'mkdir -pv /x',
    'tar -pxf a.tar',
    'ls -pa',
    'mysql -p',
    'mysql -p shop',
    'mysql -e "select 1"; cp -pr a b',
    'app --secret-file /etc/x',
    'sshpass -f f ssh -p 22 h',
    'sshpass -e ssh -p22 h',
    'app --token $TOKEN',
    'max_tokens=4096',
    'tar -C /var/lib/mysql -pxf /backup/db.tar',
    'mysql -p"$PW" db',
    'mysql -p"${PW}" db',
    'mysql -p${PW} db',
    'app --password "$PW"',
    'password="$PW"',
    'PWD=/root',
    'OLDPWD=/x',
    'token_type=bearer',
    'password_file=/etc/x',
    'Unexpected token: }',
    'Enter password:',
    'compass=north',
    'bypass=1',
    'curl -u user h',
    'curl -u "$U:$P" h',
    'curl -u admin:$PASS h',
    'docker run --user 1000:1000 img',
    'curl --user-agent a:b h',
    'sudo -u www-data ls',
    'curl -H "Authorization: Bearer $TOKEN" h',
    'mysql shop\ncp -pr a b',
    'mysql -V\nls -pa',
    'docker run --name mysql -p 3306:3306 mysql:8',
    'ls /etc/mysql -pa',
    'mysql --help',
    '  -p, --password[=name]',
  ];
  for (const input of kept) check(redactCommandText(input) === input, `redact: ${JSON.stringify(input)} is kept`);
  // Known residual: shapes the rules do not know (a path not ending in bin/, more than 32 words
  // before -p, a bare JSON `token`, XML, httpie). Pinned so a change is seen.
  const residual = ['./mysql -pS3cret', `mysql${' a'.repeat(33)} -pS3cret`, '"token": "abc"', '<password>x</password>', 'http -a user:pass h'];
  for (const input of residual) {
    check(redactCommandText(input) === input, `redact, known residual: ${JSON.stringify(input)} is stored as typed`);
  }
  // Known residual the other way: partly kept or over-masked, no leak. A container named mysql
  // reads like the program; a cluster ending in u reads like curl's -u.
  const overMasked = [
    ['password="S3"x', 'password="[redacted]"x'],
    ['docker exec mysql mkdir -pv /x', 'docker exec mysql mkdir -p[redacted] /x'],
    ['curl -ou f:x h', 'curl -ou f:[redacted] h'],
    ['Missing secret: JWT_SECRET', 'Missing secret: [redacted]'],
    // A command substitution may hold the literal, so it is masked (`(cat f)` stays readable).
    ['mysql -p$(cat f) db', 'mysql -p[redacted](cat f) db'],
    ['mysql -p"$(echo S3cret)" db', 'mysql -p"[redacted]" db'],
  ];
  for (const [input, expected] of overMasked) {
    check(redactCommandText(input) === expected, `redact, known residual: ${JSON.stringify(input)} -> ${JSON.stringify(redactCommandText(input))}`);
  }
  // Crafted lines (a banner, a log the agent reads) must not stall the sidecar: linear time.
  const adversarial = {
    'sudo -x -u x40': `sudo${' -x -u'.repeat(40)} x`,
    'env -u x64': `env${' -u'.repeat(64)}`,
    '( x16384': '('.repeat(16_384),
    'ESC[ x8192': '\x1b['.repeat(8192),
    'ESC] x8192': '\x1b]'.repeat(8192),
    '/ x16384': '/'.repeat(16_384),
    'a/ x8192 (16 KB)': ' a/'.repeat(5400),
    'mysql -x (16 KB)': `mysql${' -x'.repeat(5400)}`,
    'mysql -x y (16 KB)': `mysql${' -x y'.repeat(4000)}`,
    'mysql -x mysql (16 KB)': 'mysql -x '.repeat(1800),
    ' mysql (16 KB)': `${' mysql'.repeat(2700)} x`,
    '(mysql (16 KB)': '(mysql '.repeat(2300),
    'mysql -e "a" (16 KB)': 'mysql -e "a" '.repeat(1200),
    'sshpass -f f (16 KB)': `sshpass${' -f f'.repeat(3000)}`,
    'sshpass -e (16 KB)': `sshpass${' -e'.repeat(5400)} x`,
    'sshpass -f sshpass (16 KB)': 'sshpass -f '.repeat(1500),
    'mysql -x "mysql -x" (16 KB)': 'mysql -x " mysql -x " '.repeat(800),
  };
  for (const [label, input] of Object.entries(adversarial)) {
    const started = performance.now();
    storedOutput(input);
    storedCommand(input);
    const ms = performance.now() - started;
    check(ms < 50, `redact time: ${label} in ${ms.toFixed(1)} ms (< 50)`);
  }
  // The same on 50 KB without the window, so a quadratic rule shows (some took 250-640 ms).
  const units = [
    ['mysql ', '-x(mysql '], ['mysql ', '-x (mysql '], ['', 'mysql "a mysql b" '], ['', "mysql 'a mysql b' "], ['', 'mysql -x"mysql '],
    ['sshpass ', '-f(sshpass '], ['sshpass ', '-f x(sshpass '], ['', 'sshpass -f "sshpass '], ['', 'curl -x('], ['', 'curl "a curl b" '],
    ['', 'curl -u '], ['', 'mysql \\\n'], ['', 'mysql a\\'], ['', 'x/bin/mysql '], ['', '/bin/'], ['', '"'], ['', "'"], ['', '('],
    ['', '\\\n'], ['', 'a.'], ['', 'a-'], ['', 'sk-'], ['', 'eyJaaaaaaaaa.'], ['', 'TOKEN'], ['', 'PASSWORD'], ['', 'password'],
    ['', 'password:     '], ['', 'api-key'], ['', 'Authorization: '], ['', 'proxy-authorization:'], ['', '-----BEGIN A PRIVATE KEY-----'],
    ['', 'x://a:'], ['', 'a_'], ['', 'mysql -p shop -pX '], ['mysql ', '-p '], ['curl ', '-u user '], ['', 'curl -u a h -u b:c '],
    ['mysql ', '-pa\\('], ['curl -u a:', '\\('], ['mysql ', '\\'], ['mysql -p"', '${A}'], ['curl -u ', "'a:$"], ['', 'x://:@'],
    ['mysql -p"', '$(a'], ['curl -u "a:', '$('], ['mysql -p"', '\\"'], ['', 'mysql "a\\" mysql b" '], ['curl -u "a:', '\\" '],
  ];
  for (const [start, unit] of units) {
    const input = (start + unit.repeat(Math.ceil(51_200 / unit.length))).slice(0, 51_200);
    const started = performance.now();
    redactCommandText(input);
    const ms = performance.now() - started;
    check(ms < 100, `redact time: ${JSON.stringify(start + unit)} x 50 KB in ${ms.toFixed(1)} ms (< 100)`);
  }
  check(redactCommandText(undefined) === '' && redactCommandText(null) === '', 'redact: no text is an empty string');

  // ---- Cuts: redact first, never half a character ------------------------------------

  check(storedCommand(`echo ${'a'.repeat(10_000)}`).length === COMMAND_MAX, 'cut: a long command keeps its first 4096 units');
  const edgeSecret = storedCommand(`${'a'.repeat(4080)} --password=hunter2`);
  check(!edgeSecret.includes('hunt'), 'cut: a password crossing the 4096 cut leaves no fragment');
  const emojiCommand = storedCommand(`a${'😀'.repeat(3000)}`);
  check(emojiCommand.length <= COMMAND_MAX && emojiCommand.isWellFormed(), 'cut: a command cut inside an emoji keeps no lone surrogate');
  const emojiTail = storedOutput(`${'😀'.repeat(3000)}a`);
  check(emojiTail.length <= OUTPUT_TAIL_MAX && emojiTail.isWellFormed() && emojiTail.endsWith('a'), 'cut: an output tail cut inside an emoji keeps no lone surrogate');
  check(storedCommand('日本語'.repeat(2000)).length === COMMAND_MAX, 'cut: units, not bytes (CJK)');
  for (const n of [2048, 2049, 16_384, 16_385]) {
    check(storedOutput('x'.repeat(n)).length === 2048, `cut: an output of ${n} units keeps the last 2048`);
  }
  const tailSecret = storedOutput(`${'x'.repeat(5000)} Bearer abcdefghijklmnopqrstuvwx ${'y'.repeat(2020)}`);
  const token = 'abcdefghijklmnopqrstuvwx';
  const fragments = Array.from({ length: token.length - 3 }, (_, i) => token.slice(i, i + 4));
  check(fragments.every((f) => !tailSecret.includes(f)), 'cut: a token crossing the tail cut leaves no fragment');
  const big = `${'line of output\n'.repeat(300_000)}GITHUB_TOKEN=ghp_${'b'.repeat(36)}`;
  const t0 = Date.now();
  const bigTail = storedOutput(big);
  check(Date.now() - t0 < 2000 && bigTail.endsWith('GITHUB_TOKEN=[redacted]'), 'cut: a 4 MiB output is redacted and cut in under 2 s');
  check(storedOutput('') === null && storedOutput(undefined) === null, 'cut: no output is NULL, never an empty string');
  check(
    storedOutput('ok\npassword=\x1b[1mS3cret\x1b[0m done\n\x1b]0;title\x07end') === 'ok\npassword=[redacted] done\nend',
    'cut: terminal escapes are stripped before the redaction',
  );

  // ---- vps_run writes one row per call that reached ssh ------------------------------

  const ok = spy({ ok: true, output: `done GITHUB_TOKEN=ghp_${'c'.repeat(36)}`, exitCode: 0, timedOut: false }, 20);
  const okRun = runCaptured({ server_id: 'live-1', command: 'mysql -pS3cret -e "select 1" --password=hunter2' }, ok.run);
  const okRow = lastRow();
  check(okRun.reply === `✓ live (live.example.invalid)\n\ndone GITHUB_TOKEN=ghp_${'c'.repeat(36)}`, 'ok: the reply is unchanged');
  check(count() === 1 && okRow.ok === 1 && okRow.exit_code === 0 && okRow.source === 'vps_run', 'ok: one row, ok, exit 0');
  check(okRow.duration_ms >= 15 && okRow.duration_ms < 10_000, `ok: duration is the ssh call's (${okRow.duration_ms} ms)`);
  check(okRow.server_id === 'live-1' && okRow.project_id === PROJECT && okRow.run_id === 'run-1', 'ok: server, Project and run are kept');
  check(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/.test(okRow.created_at), 'ok: created_at is UTC ISO, fixed width');
  check(
    okRow.command === 'mysql -p[redacted] -e "select 1" --password=[redacted]' && !okRow.command.includes('S3cret'),
    'ok: the stored command is redacted',
  );
  check(okRow.output_tail === 'done GITHUB_TOKEN=[redacted]', 'ok: the stored output is redacted');

  const failRun = runCaptured(
    { server_id: 'live-1', command: 'make deploy' },
    spy({ ok: false, output: `${'x'.repeat(10_000)}\nBearer abcdefghijklmnop`, exitCode: 2, timedOut: false }).run,
  );
  const failRow = lastRow();
  check(failRun.reply.startsWith('✗ live (live.example.invalid)\n\nxxx'), 'failed: the reply is unchanged');
  check(
    failRow.ok === 0 && failRow.exit_code === 2 && failRow.output_tail?.length <= OUTPUT_TAIL_MAX && failRow.output_tail?.endsWith('Bearer [redacted]'),
    'failed: ok 0, exit code kept, tail cut and redacted',
  );

  runCaptured({ server_id: 'live-1', command: 'sleep 99' }, spy({ ok: false, output: 'Timed out after 1s', exitCode: null, timedOut: true }).run);
  const timeoutRow = lastRow();
  check(timeoutRow.ok === 0 && timeoutRow.exit_code === null && timeoutRow.output_tail === 'Timed out after 1s', 'timeout: ok 0, no exit code');

  runCaptured({ server_id: 'live-1', command: 'true' }, spy({ ok: false, output: 'spawnSync ssh ENOENT', exitCode: null, timedOut: false }).run);
  check(lastRow().exit_code === null && lastRow().ok === 0, 'ssh could not start: a row with no exit code');

  runCaptured({ server_id: 'live-1', command: `echo ${'a'.repeat(10_000)}` }, spy({ ok: true, output: '(no output)', exitCode: 0 }).run);
  check(lastRow().command?.length === COMMAND_MAX, 'long command: stored cut to 4096');

  process.env.PUPPETEER_RUN_ID = '';
  runCaptured({ server_id: 'live-1', command: 'uptime' }, spy({ ok: true, output: 'up', exitCode: 0 }).run);
  check(lastRow().run_id === null, 'an empty run id is stored as NULL');
  process.env.PUPPETEER_RUN_ID = 'run-1';

  // ---- A refused call writes nothing -------------------------------------------------

  const before = count();
  for (const [label, args, projectId] of [
    ['another project\'s server', { server_id: 'other-1', command: 'true' }, PROJECT],
    ['an unknown server', { server_id: 'missing-1', command: 'true' }, PROJECT],
    ['no project', { server_id: 'live-1', command: 'true' }, null],
    ['an empty command', { server_id: 'live-1', command: '   ' }, PROJECT],
    ['a non-string command', { server_id: 'live-1', command: 42 }, PROJECT],
  ]) {
    if (projectId === null) delete process.env.PUPPETEER_PROJECT_ID;
    const s = spy({ ok: true, output: 'up', exitCode: 0 });
    const r = runCaptured(args, s.run);
    process.env.PUPPETEER_PROJECT_ID = PROJECT;
    check(r.refused !== null && s.seen.length === 0 && count() === before, `refused (${label}): no ssh, no row`);
  }

  // ---- Prune: rows older than 30 days go, of every server ----------------------------

  const insertAt = storeDb().prepare(
    "INSERT INTO server_commands (id, server_id, command, ok, duration_ms, created_at) VALUES (?, 'other-1', 'old', 1, 1, ?)",
  );
  const iso = (ms) => new Date(ms).toISOString();
  insertAt.run('old-31', iso(Date.now() - 31 * DAY));
  insertAt.run('old-29', iso(Date.now() - 29 * DAY));
  runCaptured({ server_id: 'live-1', command: 'uptime' }, spy({ ok: true, output: 'up', exitCode: 0 }).run);
  const ids = new Set(rows().map((r) => r.id));
  check(!ids.has('old-31') && ids.has('old-29'), 'prune: a 31-day-old row of another server goes, a 29-day-old one stays');

  const now = Date.parse('2027-03-01T12:00:00.000Z');
  insertAt.run('edge-out', iso(now - 30 * DAY - 1));
  insertAt.run('edge-in', iso(now - 30 * DAY + 1));
  insertAt.run('future', iso(now + DAY));
  recordVpsRun({ serverId: 'live-1', command: 'uptime', result: { ok: true, output: 'up', exitCode: 0 }, durationMs: 3 }, now);
  const afterEdge = new Set(rows().map((r) => r.id));
  check(!afterEdge.has('edge-out') && afterEdge.has('edge-in') && afterEdge.has('future'), 'prune: the 30-day edge is exact to the millisecond');
  const plan = storeDb()
    .prepare('EXPLAIN QUERY PLAN DELETE FROM server_commands WHERE created_at < ?')
    .all('2026-01-01T00:00:00.000Z')
    .map((r) => r.detail)
    .join(' ');
  check(plan.includes('idx_server_commands_created'), 'prune: the DELETE uses the created_at index');

  // ---- A failed write never changes the reply ----------------------------------------

  const marker = 'MARKER-9f3a';
  storeDb().exec('CREATE TRIGGER no_prune BEFORE DELETE ON server_commands BEGIN SELECT RAISE(ABORT, \'prune blocked\'); END');
  // The trigger only fires on a row to delete.
  insertAt.run('old-40', iso(Date.now() - 40 * DAY));
  const beforePrune = count();
  const pruneFail = runCaptured({ server_id: 'live-1', command: `echo ${marker}` }, spy({ ok: true, output: marker, exitCode: 0 }).run);
  storeDb().exec('DROP TRIGGER no_prune');
  check(pruneFail.reply === `✓ live (live.example.invalid)\n\n${marker}`, 'prune fails: the reply is unchanged');
  check(count() === beforePrune + 1, 'prune fails: the new row is kept');
  check(
    /vps_run log prune failed/.test(pruneFail.stderr) && !pruneFail.stderr.includes(marker),
    'prune fails: one stderr line, without the command or output',
  );

  storeDb().exec('DROP TABLE server_commands');
  const writeFail = runCaptured({ server_id: 'live-1', command: `echo ${marker}` }, spy({ ok: true, output: marker, exitCode: 0 }).run);
  storeDb().exec(logMigration);
  check(writeFail.reply === `✓ live (live.example.invalid)\n\n${marker}`, 'write fails: the reply is unchanged');
  const lines = writeFail.stderr.split('\n').filter(Boolean);
  check(
    lines.length === 1 && lines[0].includes('vps_run log write failed for server live-1') && !writeFail.stderr.includes(marker),
    'write fails: exactly one stderr line with the server id, without the command or output',
  );

  // A read-only DB, then one another process holds locked (the store waits 100 ms, not 10 s).
  const failedWrite = (label, reason, setUp, tearDown) => {
    const before = count();
    const ssh = spy({ ok: true, output: marker, exitCode: 0 });
    let got;
    try {
      setUp();
      got = runCaptured({ server_id: 'live-1', command: `mysql -p${marker}` }, ssh.run);
    } finally {
      tearDown();
    }
    check(got.reply === `✓ live (live.example.invalid)\n\n${marker}` && got.refused === null && ssh.seen.length === 1, `${label}: the reply is unchanged`);
    const errLines = got.stderr.split('\n').filter(Boolean);
    check(
      errLines.length === 1 && errLines[0].includes('vps_run log write failed for server live-1') && reason.test(errLines[0]) && !got.stderr.includes(marker),
      `${label}: one stderr line with the server id and the reason, without the command or output (${JSON.stringify(errLines)})`,
    );
    check(count() === before, `${label}: no row is written`);
    recordVpsRun({ serverId: 'live-1', command: 'uptime', result: { ok: true, output: 'up', exitCode: 0 }, durationMs: 1 });
    check(count() === before + 1, `${label}: the next write works`);
  };
  failedWrite(
    'read-only DB',
    /readonly/i,
    () => storeDb().exec('PRAGMA query_only = ON'),
    () => storeDb().exec('PRAGMA query_only = OFF'),
  );
  const locker = new DatabaseSync(dbPath);
  failedWrite(
    'locked DB',
    /locked/i,
    () => {
      locker.exec('BEGIN EXCLUSIVE');
      storeDb().exec('PRAGMA busy_timeout = 100');
    },
    () => {
      // A setUp that failed half-way may have left no transaction to roll back.
      if (locker.isTransaction) locker.exec('ROLLBACK');
      locker.close();
      storeDb().exec('PRAGMA busy_timeout = 10000');
    },
  );

  // ---- Several sidecar processes at once ---------------------------------------------

  const empty = count();
  const children = Array.from({ length: 5 }, (_, i) =>
    new Promise((resolve) => {
      const env = { ...process.env, PUPPETEER_RUN_ID: `conc-${i}` };
      const child = spawn(process.execPath, [SELF, '--child'], { env, stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true });
      let err = '';
      child.stderr.on('data', (d) => (err += d));
      child.on('close', (code) => resolve({ code, err }));
    }),
  );
  const done = await Promise.all(children);
  const concurrent = storeDb().prepare("SELECT COUNT(*) AS n, COUNT(DISTINCT id) AS d FROM server_commands WHERE run_id LIKE 'conc-%'").get();
  check(
    done.every((c) => c.code === 0 && !/vps_run log|SQLITE|locked/i.test(c.err)) && concurrent.n === 100 && concurrent.d === 100 && count() === empty + 100,
    `concurrent: 5 processes x 20 calls write 100 rows, no error (${done.map((c) => c.code).join(',')})`,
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
