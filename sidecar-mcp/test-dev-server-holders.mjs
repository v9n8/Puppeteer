#!/usr/bin/env node
// Who a dev server is, per OS (lib/dev-server-holders.mjs), against the fixtures the app's
// Rust tests read (src-tauri/src/procs/dev_server_fixtures/, outside the bundled sidecar):
//   - Linux `/proc/net/tcp{,6}` rows, socket inodes → pids, fdinfo write flags, log holders,
//     and one `/proc` walk for a list of servers;
//   - Windows `netstat -ano` listening rows (IPv4 + IPv6, any language) and the image guard
//     that keeps an unrelated port owner from counting as the server;
//   - the Start / Stop decisions when nobody can tell who writes the log, and Stop on Windows
//     through `taskkill /T /F`;
//   - the launch command keeps the bare `pnpm` (the agent's shell resolves `pnpm.cmd`).
// Pure: no process is started.
//
// Usage: node sidecar-mcp/test-dev-server-holders.mjs

import { readFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  TCP_LISTEN,
  fdinfoWrites,
  listeningInodes,
  logHolders,
  logWriters,
  logWritersMany,
  ownerSuffix,
  parseLsof,
  parseNetstatAno,
  parseProcNetTcp,
  parseTasklistCsv,
  pidsForInodes,
  portOwners,
  portServers,
  socketInode,
  stopError,
  taskkillArgs,
  uncheckedNote,
  unknownReason,
  writersByLog,
} from './lib/dev-server-holders.mjs';
import { buildLaunchCommand } from './lib/dev-servers.mjs';

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const fixture = (name) => readFileSync(new URL(`../src-tauri/src/procs/dev_server_fixtures/${name}`, import.meta.url), 'utf8');

// ---- Linux /proc (the fixtures are little-endian text, as on x86 / ARM) --------------------

const tcp = parseProcNetTcp(fixture('proc_net_tcp.txt'));
check(
  same(tcp, [
    { addr: '127.0.0.1', port: 8080, state: TCP_LISTEN, inode: 41001 },
    { addr: '0.0.0.0', port: 22, state: TCP_LISTEN, inode: 41002 },
    { addr: '127.0.0.1', port: 8080, state: 1, inode: 41003 },
  ]),
  '/proc/net/tcp: rows read, header and garbled lines skipped',
);
const tcp6 = parseProcNetTcp(fixture('proc_net_tcp6.txt'));
check(tcp6.length === 3 && tcp6[0].addr === '0:0:0:0:0:0:0:1' && tcp6[0].port === 5173, '/proc/net/tcp6: ::1 listener');
check(tcp6[1].addr === '0:0:0:0:0:ffff:7f00:1' && tcp6[1].port === 8080, '/proc/net/tcp6: ::ffff:127.0.0.1 listener');
check(same([...listeningInodes([...tcp, ...tcp6], 8080)], [41001, 42002]), 'listening inodes of a port: LISTEN rows only, v4 + v6');

check(socketInode('socket:[41001]') === 41001 && socketInode('pipe:[1]') === null, 'socket inode from an fd link');
const pairs = [[500, 'socket:[41001]'], [600, 'socket:[99]'], [700, '/dev/null'], [1, 'socket:[41001]'], [900, 'socket:[41001]']];
check(same(pidsForInodes(pairs, new Set([41001]), 900), [500]), 'inodes → pids, never pid 1 or this process');

const W = fixture('fdinfo_write.txt');
const RW = fixture('fdinfo_readwrite.txt');
const R = fixture('fdinfo_read.txt');
check(fdinfoWrites(W) && fdinfoWrites(RW) && !fdinfoWrites(R) && !fdinfoWrites('pos:\t0\n'), 'fdinfo: writers told from readers');
const log = '/home/me/app/.puppeteer/dev-servers/web.log';
const rows = [[100, log, W], [200, log, R], [300, `${log} (deleted)`, RW], [400, `${log}.old`, W], [1, log, W], [900, log, W]];
check(same(logHolders(rows, log, 900), [100, 300]), 'log holders: writers of this log only, (deleted) kept');

// A list of several servers reads every fd once, and each answer is that log's alone.
const base = '/home/me/app/.puppeteer/dev-servers';
const logs = ['web', 'api', 'docs'].map((n) => `${base}/${n}.log`);
const links = [
  [100, '/proc/100', '1', logs[0]],
  [100, '/proc/100', '2', logs[0]],
  [200, '/proc/200', '1', logs[1]],
  [300, '/proc/300', '3', logs[1]],
  [400, '/proc/400', '1', '/dev/null'],
  [500, '/proc/500', '1', `${logs[0]} (deleted)`],
  [900, '/proc/900', '1', logs[2]],
];
let walks = 0;
const infoRead = [];
const readInfo = (dir, fd) => {
  infoRead.push(`${dir}/${fd}`);
  return dir === '/proc/300' ? R : W;
};
const all = writersByLog(logs, () => (walks++, links), readInfo, 900);
check(walks === 1, 'several logs: one /proc walk');
check(same(all, [[100, 500], [200], []]), 'several logs: writers per log, (deleted) kept, a reader and this process left out');
check(!infoRead.includes('/proc/400/1'), 'several logs: fdinfo read only for an fd on one of them');
check(logs.every((l, i) => same(writersByLog([l], () => links, readInfo, 900)[0], all[i])), 'several logs: each answer equals the single lookup');
check(same(writersByLog([], () => { throw new Error('walked'); }, readInfo, 900), []), 'no log: no walk');
const gone = join(tmpdir(), `pp-no-such-log-${process.pid}.log`);
check(same(logWritersMany([[gone, {}], [`${gone}2`, {}]], 'linux'), [[], []]), 'several logs: a missing log has no writer');

// ---- Windows netstat + image guard -----------------------------------------------------------

const netstat = fixture('netstat_ano.txt');
const listening = [[135, 1044], [3000, 8800], [5173, 7400], [8080, 6200]];
check(same(parseNetstatAno(netstat), listening), 'netstat -ano: listening rows, IPv4 + IPv6, localized state word');
check(same(parseNetstatAno(netstat.replace(/\n/g, '\r\n')), listening), 'netstat -ano: CRLF');
const images = parseTasklistCsv('"node.exe","7400","Console","1","50,000 K"\r\n"postgres.exe","6200","Services","0","9,000 K"\r\nINFO: x\r\n');
check(same(images, [[7400, 'node.exe'], [6200, 'postgres.exe']]), 'tasklist CSV: pid → image');
check(same(portServers([7400, 6200], images, ['node', 'pnpm']), [7400]), 'port owners: only node / the command counts');
check(same(portServers([6200], images, ['node', 'pnpm']), []), 'port owners: postgres on the port is never the server');

// ---- Lookups and decisions -------------------------------------------------------------------

check(same(parseLsof('p100\nf1\naw\np200\nar\np1\naw\np300\nau\n', 300), [100]), 'lsof (macOS): writers only');
const dir = mkdtempSync(join(tmpdir(), 'puppeteer-holders-'));
check(same(logWriters(join(dir, 'none.log'), { port: 1 }), []), 'no log yet: nobody writes it, on every OS');
writeFileSync(join(dir, 'web.log'), '');
check(logWriters(join(dir, 'web.log'), { name: 'web', command: 'pnpm' }, 'win32') === null, 'windows, no port declared: cannot tell');
check(portOwners(5173, 'darwin') === null, 'macOS: no port owner lookup (the probe alone)');

const v = (pids, extra = {}) => ({ name: 'web', port: 5173, portBusy: false, ...extra, pids });
check(uncheckedNote(v(null)).includes('Could not check for another copy') && uncheckedNote(v([])) === '', 'start: unknown goes on, with one line saying so');
check(/lsof is not available/.test(stopError(v(null), 'darwin')), 'stop, unknown on macOS: names lsof');
for (const os of ['linux', 'win32']) {
  const e = stopError(v(null), os);
  check(/^Cannot find the processes of "web"/.test(e) && !/lsof/.test(e), `stop, unknown on ${os}: no lsof in the message`);
}
check(/not running from its declared command/.test(stopError(v([]))), 'stop, none: not running (distinct message)');
check(/left alone/.test(stopError(v([], { portBusy: true }))), 'stop, none + port busy: the owner is left alone');
check(stopError(v([42])) === null, 'stop, writers found: go on');
check(unknownReason('darwin') === 'lsof unavailable' && !/lsof/.test(unknownReason('linux')), 'list: the unknown reason per OS');
check(ownerSuffix([7400, 7401]) === ' (pid 7400, 7401)' && ownerSuffix([]) === '' && ownerSuffix(null) === '', 'a taken port names its owner when known');
check(same(taskkillArgs(7400), ['/PID', '7400', '/T', '/F']), 'stop on Windows: taskkill of the whole tree');

const launch = buildLaunchCommand(dir, { name: 'web', command: 'pnpm', args: ['dev'], cwd: '.' });
check(/&& pnpm dev /.test(launch) && !/pnpm\.cmd/i.test(launch), 'launch: the bare pnpm, resolved by the agent\'s shell');
rmSync(dir, { recursive: true, force: true });

if (failures.length) {
  process.stdout.write(`\n${failures.length} FAIL\n`);
  process.exit(1);
}
process.stdout.write('\nall ok\n');
