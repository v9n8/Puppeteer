// Who a dev server is, per OS: the processes writing its log. The twin of the app's
// `src-tauri/src/procs/dev_server_holders.rs` (+ `dev_server_proc.rs`, `dev_server_netstat.rs`),
// so both sides find the same server:
//   - macOS: `lsof` on the log;
//   - Linux: `/proc/*/fd` + `fdinfo`, no `lsof` needed; a list of servers walks `/proc` once;
//   - Windows: the `node` (or the command itself) listening on the declared port
//     (`netstat -ano`); no port declared, no answer. The app asks the Restart Manager
//     for the log's holders instead; Node has no binding for it, so this side keeps
//     the port guess.
// Three answers: pids, `[]` (none), `null` (cannot tell). The parsers are pure and run
// on every OS against the fixtures the Rust tests read.

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const TIMEOUT_MS = 5000;
export const TCP_LISTEN = 0x0a;

/** `lsof -F pa` output → pids holding the file open for writing; never pid 1 or `me`. */
export function parseLsof(out, me) {
  const pids = new Set();
  let pid = 0;
  for (const line of out.split('\n')) {
    if (line.startsWith('p')) pid = Number(line.slice(1));
    else if (line.startsWith('a') && /[wu]/.test(line) && Number.isInteger(pid) && pid > 1 && pid !== me) pids.add(pid);
  }
  return [...pids].sort((a, b) => a - b);
}

// The kernel prints each 32-bit word of the address as a host-order number.
function hexAddr(hex) {
  if (!/^[0-9A-Fa-f]+$/.test(hex) || (hex.length !== 8 && hex.length !== 32)) return null;
  const buf = Buffer.alloc(hex.length / 2);
  for (let i = 0; i < hex.length; i += 8) {
    const word = parseInt(hex.slice(i, i + 8), 16);
    if (os.endianness() === 'LE') buf.writeUInt32LE(word, i / 2);
    else buf.writeUInt32BE(word, i / 2);
  }
  if (buf.length === 4) return [...buf].join('.');
  const groups = [];
  for (let i = 0; i < 16; i += 2) groups.push(buf.readUInt16BE(i).toString(16));
  return groups.join(':');
}

/** `/proc/net/tcp` / `tcp6` text → `{ addr, port, state, inode }`; header and garbled lines skipped. */
export function parseProcNetTcp(text) {
  const rows = [];
  for (const line of text.split('\n')) {
    const f = line.trim().split(/\s+/);
    if (f.length < 10 || !f[0].endsWith(':')) continue;
    const [addrHex, portHex] = f[1].split(':');
    const addr = hexAddr(addrHex ?? '');
    if (addr === null || !/^[0-9A-Fa-f]{1,4}$/.test(portHex ?? '') || !/^[0-9A-Fa-f]{1,2}$/.test(f[3]) || !/^\d+$/.test(f[9])) continue;
    rows.push({ addr, port: parseInt(portHex, 16), state: parseInt(f[3], 16), inode: Number(f[9]) });
  }
  return rows;
}

export const listeningInodes = (rows, port) =>
  new Set(rows.filter((r) => r.state === TCP_LISTEN && r.port === port && r.inode !== 0).map((r) => r.inode));

/** `socket:[123]` → 123, else null. */
export function socketInode(link) {
  const m = /^socket:\[(\d+)\]$/.exec(link);
  return m ? Number(m[1]) : null;
}

/** Pids with an fd on one of `inodes`, from `[pid, link]` pairs; never pid 1 or `me`. */
export function pidsForInodes(pairs, inodes, me) {
  const pids = new Set(pairs.filter(([pid, link]) => pid > 1 && pid !== me && inodes.has(socketInode(link))).map(([pid]) => pid));
  return [...pids].sort((a, b) => a - b);
}

/** Whether fdinfo text describes an fd open for writing (`O_WRONLY` / `O_RDWR`; `flags` is octal). */
export function fdinfoWrites(text) {
  const m = /^flags:\s*([0-7]+)\s*$/m.exec(text);
  return m ? [1, 2].includes(parseInt(m[1], 8) & 3) : false;
}

/** Pids writing `log`, from `[pid, link, fdinfo]` rows (` (deleted)` kept); never pid 1 or `me`. */
export function logHolders(rows, log, me) {
  const isLog = (link) => (link.endsWith(' (deleted)') ? link.slice(0, -' (deleted)'.length) : link) === log;
  const pids = new Set(rows.filter(([pid, link, info]) => pid > 1 && pid !== me && isLog(link) && fdinfoWrites(info)).map(([pid]) => pid));
  return [...pids].sort((a, b) => a - b);
}

const stripDeleted = (link) => (link.endsWith(' (deleted)') ? link.slice(0, -' (deleted)'.length) : link);

/**
 * Pids writing each of `logs`, from one walk of every fd: `walk()` lists `[pid, proc dir, fd,
 * link]` and runs at most once, whatever the number of logs; `readInfo(procDir, fd)` reads the
 * fdinfo of an fd on one of them (`null` when gone). One answer per log, as `logHolders`.
 */
export function writersByLog(logs, walk, readInfo, me) {
  if (!logs.length) return [];
  const wanted = new Set(logs);
  const rows = [];
  for (const [pid, dir, fd, link] of walk()) {
    if (!wanted.has(stripDeleted(link))) continue;
    const info = readInfo(dir, fd);
    if (info !== null) rows.push([pid, link, info]);
  }
  return logs.map((log) => logHolders(rows, log, me));
}

const portOf = (addr) => {
  const i = addr.lastIndexOf(':');
  return i < 0 || !/^\d+$/.test(addr.slice(i + 1)) ? null : Number(addr.slice(i + 1));
};

/** `netstat -ano` text → `[port, pid]` of listening TCP sockets; listening = foreign port 0 (the state word is localized). */
export function parseNetstatAno(text) {
  const seen = new Map();
  for (const line of text.split(/\r?\n/)) {
    const f = line.trim().split(/\s+/);
    if (f.length < 5 || f[0].toLowerCase() !== 'tcp' || portOf(f[2]) !== 0) continue;
    const port = portOf(f[1]);
    const pid = /^\d+$/.test(f[f.length - 1]) ? Number(f[f.length - 1]) : 0;
    if (port !== null && pid !== 0) seen.set(`${port}/${pid}`, [port, pid]);
  }
  return [...seen.values()].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
}

/** `tasklist /FO CSV /NH` text → `[pid, image]`. */
export function parseTasklistCsv(text) {
  const rows = [];
  for (const line of text.split(/\r?\n/)) {
    const m = /^"([^"]*)","(\d+)"/.exec(line.trim());
    if (m) rows.push([Number(m[2]), m[1]]);
  }
  return rows;
}

const imageStem = (image) => image.split(/[\\/]/).pop().toLowerCase().replace(/\.exe$/, '');

/** Of `owners`, those whose image (`[pid, image]`) is named like one of `stems`. */
export function portServers(owners, images, stems) {
  const want = stems.map(imageStem);
  return owners.filter((pid) => images.some(([p, image]) => p === pid && want.includes(imageStem(image))));
}

// ---- Lookups on this machine -------------------------------------------------------------

function lsofWriters(file) {
  let out;
  try {
    out = execFileSync('lsof', ['-F', 'pa', '--', file], { encoding: 'utf8', timeout: TIMEOUT_MS, stdio: ['ignore', 'pipe', 'ignore'], windowsHide: true });
  } catch (e) {
    // lsof exits 1 when nobody has the file open; anything else means it cannot tell.
    if (e.status !== 1) return null;
    out = e.stdout || '';
  }
  return parseLsof(out, process.pid);
}

// Every readable `/proc/<pid>/fd/<n>`: [pid, fd dir, n, link]. Another user's pid is skipped.
function fdLinks() {
  const out = [];
  for (const name of fs.readdirSync('/proc')) {
    if (!/^\d+$/.test(name)) continue;
    const dir = path.join('/proc', name, 'fd');
    let fds;
    try {
      fds = fs.readdirSync(dir);
    } catch {
      continue;
    }
    for (const fd of fds) {
      try {
        out.push([Number(name), path.join('/proc', name), fd, fs.readlinkSync(path.join(dir, fd))]);
      } catch {
        // Closed meanwhile.
      }
    }
  }
  return out;
}

const readFdinfo = (dir, fd) => {
  try {
    return fs.readFileSync(path.join(dir, 'fdinfo', fd), 'utf8');
  } catch {
    return null; // Closed meanwhile.
  }
};

// The writers of each of `files`, from one `/proc` walk; all `null` without `/proc`.
function procWritersMany(files) {
  try {
    fs.readdirSync('/proc/self/fd');
  } catch {
    return files.map(() => null);
  }
  const logs = files.map((file) => {
    try {
      return fs.realpathSync(file);
    } catch {
      return file; // Gone meanwhile: compare the path as given.
    }
  });
  return writersByLog(logs, fdLinks, readFdinfo, process.pid);
}

function procPortOwners(port) {
  const read = (f) => {
    try {
      return fs.readFileSync(f, 'utf8');
    } catch {
      return null;
    }
  };
  const v4 = read('/proc/net/tcp');
  const v6 = read('/proc/net/tcp6');
  if (v4 === null && v6 === null) return null;
  const inodes = listeningInodes([...parseProcNetTcp(v4 ?? ''), ...parseProcNetTcp(v6 ?? '')], port);
  if (!inodes.size) return [];
  return pidsForInodes(fdLinks().map(([pid, , , link]) => [pid, link]), inodes, process.pid);
}

const system32 = (exe) => path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', exe);

function netstatPortOwners(port) {
  const run = (proto) => {
    try {
      return parseNetstatAno(
        execFileSync(system32('netstat.exe'), ['-ano', '-p', proto], { encoding: 'utf8', timeout: TIMEOUT_MS, stdio: ['ignore', 'pipe', 'ignore'], windowsHide: true }),
      );
    } catch {
      return null;
    }
  };
  const v4 = run('TCP');
  const v6 = run('TCPv6');
  if (v4 === null && v6 === null) return null;
  return [...new Set([...(v4 ?? []), ...(v6 ?? [])].filter(([p]) => p === port).map(([, pid]) => pid))].sort((a, b) => a - b);
}

function windowsWriters(entry) {
  if (entry?.port == null) return null;
  const owners = netstatPortOwners(entry.port);
  if (owners === null || !owners.length) return owners;
  let images;
  try {
    images = parseTasklistCsv(
      execFileSync(system32('tasklist.exe'), ['/FO', 'CSV', '/NH'], { encoding: 'utf8', timeout: TIMEOUT_MS, stdio: ['ignore', 'pipe', 'ignore'], windowsHide: true }),
    );
  } catch {
    return null;
  }
  return portServers(owners, images, ['node', entry.command]);
}

/**
 * Pids writing `file`, `entry`'s log: the processes its launch command started (a
 * `tail -f` only reads it). `[]` when none, `null` when this system cannot tell.
 */
export function logWriters(file, entry, platform = process.platform) {
  if (!fs.existsSync(file)) return [];
  if (platform === 'linux') return procWritersMany([file])[0];
  if (platform === 'win32') return windowsWriters(entry);
  return lsofWriters(file);
}

/** `logWriters` of each `[file, entry]`, in order; Linux walks `/proc` once for all of them. */
export function logWritersMany(items, platform = process.platform) {
  if (platform !== 'linux') return items.map(([file, entry]) => logWriters(file, entry, platform));
  const exists = items.map(([file]) => fs.existsSync(file));
  const found = procWritersMany(items.filter((_, i) => exists[i]).map(([file]) => file));
  let k = 0;
  return exists.map((e) => (e ? found[k++] : []));
}

/** Pids listening on `port`, to name a port's owner; `null` when this system cannot tell. */
export function portOwners(port, platform = process.platform) {
  if (platform === 'linux') return procPortOwners(port);
  if (platform === 'win32') return netstatPortOwners(port);
  return null;
}

// ---- Decisions (the same as the app's Start / Stop) -----------------------------------------

/** Why the writers are unknown, for `dev_server_list`. */
export const unknownReason = (platform = process.platform) =>
  platform === 'darwin' ? 'lsof unavailable' : 'cannot see who writes its log';

/** The line Start adds when nobody can tell whether a copy writes the log (Start goes on). */
export const uncheckedNote = (v) =>
  v.pids === null
    ? `\nCould not check for another copy of "${v.name}" on this system; if one runs, the command overwrites its log.`
    : '';

/** The error Stop gives when there is nothing to stop, or `null` to go on with `v.pids`. */
export function stopError(v, platform = process.platform) {
  if (v.pids === null) {
    const why = platform === 'darwin' ? 'lsof is not available' : 'this system does not show which process writes its log';
    return `Cannot find the processes of "${v.name}": ${why}.`;
  }
  if (!v.pids.length) {
    return (
      `"${v.name}" is not running from its declared command.` +
      (v.portBusy ? ` Port ${v.port} is in use by a process this tool did not start; it is left alone.` : '')
    );
  }
  return null;
}

/** ` (pid …)` for a taken port when its owner is known. */
export const ownerSuffix = (owners) => (owners?.length ? ` (pid ${owners.join(', ')})` : '');

/** The `taskkill` argv that ends `pid` and its tree on Windows. */
export const taskkillArgs = (pid) => ['/PID', String(pid), '/T', '/F'];

/** Ask `pids` to stop: SIGTERM, or on Windows (no signals) `taskkill /T /F` of each tree. */
export function stopPids(pids, platform = process.platform) {
  for (const pid of pids) {
    try {
      if (platform === 'win32') {
        execFileSync(system32('taskkill.exe'), taskkillArgs(pid), { stdio: 'ignore', timeout: TIMEOUT_MS, windowsHide: true });
      } else {
        process.kill(pid, 'SIGTERM');
      }
    } catch {
      // Already gone.
    }
  }
}
