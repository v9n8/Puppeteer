#!/usr/bin/env node
// Node's compile cache for the built-in MCP servers (index.mjs, google.mjs).
// Part A drives lib/compile-cache.mjs with a fake `node:module`: a Node without
// enableCompileCache (< 22.1) or a cache that cannot open must leave the server
// running and print nothing to stdout (the folder rules and the copy check are
// in sidecar/test-compile-cache.mjs). Part B starts each real entry with home
// and temp dirs in a fresh folder: the cache must hold the server's modules (so
// it was on before they compiled), in the home side, and stdout must carry
// only JSON-RPC.
//
// Run: node test-compile-cache.mjs   (from the sidecar-mcp/ dir)
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import * as nodeModule from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startCompileCache } from './lib/compile-cache.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const FAILED = 0;
const ENABLED = 1;

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

// ── Part A: the helper alone ───────────────────────────────────────────────

const fakeModule = (enable) => ({ enableCompileCache: enable, constants: { compileCacheStatus: { FAILED, ENABLED } } });

{
  const warns = [];
  const r = startCompileCache({}, (m) => warns.push(m));
  check(r === null && warns.length === 0, 'a Node without enableCompileCache runs on silently');
}
{
  const calls = [];
  const warns = [];
  const r = startCompileCache(fakeModule((...a) => { calls.push(a); return { status: ENABLED, directory: '/c' }; }), (m) => warns.push(m), '/c');
  check(calls.length === 1 && calls[0][0] === '/c', 'enableCompileCache is called once, with the folder');
  check(r?.status === ENABLED && warns.length === 0, 'an enabled cache warns nothing');
}
{
  const warns = [];
  const r = startCompileCache(fakeModule(() => ({ status: FAILED, message: 'EACCES' })), (m) => warns.push(m), '/c');
  check(r?.status === FAILED, 'a cache that cannot open is reported, not thrown');
  check(warns.length === 1 && warns[0].includes('EACCES'), 'a cache that cannot open says why on the warn channel');
}
{
  const warns = [];
  let r;
  let threw = false;
  try {
    r = startCompileCache(fakeModule(() => { throw new Error('boom'); }), (m) => warns.push(m), '/c');
  } catch {
    threw = true;
  }
  check(!threw && r === null, 'a throwing enableCompileCache does not stop the server');
  check(warns.length === 1 && warns[0].includes('boom'), 'a throwing enableCompileCache says why on the warn channel');
}

// ── Part B: the real entries ───────────────────────────────────────────────

/** Run `entry` once with home and temp dirs under `root`; resolve with its stdout. */
function runEntry(entry, root, env = {}) {
  return new Promise((resolve, reject) => {
    const home = join(root, 'home');
    const tmp = join(root, 'tmp');
    mkdirSync(home);
    mkdirSync(tmp);
    const childEnv = {
      ...process.env, HOME: home, USERPROFILE: home, XDG_CACHE_HOME: join(home, '.xdg'), LOCALAPPDATA: join(home, 'AppData', 'Local'),
      TMPDIR: tmp, TEMP: tmp, TMP: tmp, ...env,
    };
    // Either would turn the cache on before the entry runs and hide what it does.
    delete childEnv.NODE_COMPILE_CACHE;
    delete childEnv.NODE_DISABLE_COMPILE_CACHE;
    const child = spawn(process.execPath, [join(HERE, entry)], { env: childEnv, stdio: ['pipe', 'pipe', 'pipe'] });
    let out = '';
    child.stdout.on('data', (d) => (out += d));
    child.on('error', reject);
    child.on('close', () => resolve(out));
    child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'initialize', params: {} })}\n`);
    child.stdin.end();
  });
}

/** Cache files under `dir`, recursively; none when it does not exist. */
function cacheFilesUnder(dir) {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile() && join(e.parentPath ?? e.path, e.name).includes('node-compile-cache'));
}

const hasCache = typeof nodeModule.enableCompileCache === 'function';
for (const [entry, body, env] of [['index.mjs', 'main.mjs', {}], ['google.mjs', 'google-main.mjs', { GOOGLE_ACCOUNTS: '[]', PUPPETEER_PROXY_URL: '', PUPPETEER_PROXY_TOKEN: '' }]]) {
  const root = mkdtempSync(join(tmpdir(), 'puppeteer-compile-cache-'));
  try {
    const out = await runEntry(entry, root, env);
    const lines = out.split('\n').filter((l) => l.trim());
    let frames = true;
    for (const l of lines) {
      try { JSON.parse(l); } catch { frames = false; }
    }
    check(out.startsWith('{') && frames, `${entry}: stdout starts with and carries only JSON-RPC frames`);
    check(lines.some((l) => JSON.parse(l).id === 1), `${entry}: answers initialize`);
    if (hasCache) {
      // The entry and the helper compile before the cache is on; the body and
      // every module it imports after it, so each of them must be in the cache.
      const cached = cacheFilesUnder(join(root, 'home')).length;
      const source = readFileSync(join(HERE, body), 'utf8');
      const floor = 1 + new Set([...source.matchAll(/\bfrom '(\.\.?\/[^']+)'/g)].map((m) => m[1])).size;
      check(cached >= floor, `${entry}: ${body} and its ${floor - 1} local imports land in the user cache folder (${cached} files)`);
      check(cacheFilesUnder(join(root, 'tmp')).length === 0, `${entry}: nothing lands in the temp dir`);
    } else {
      process.stdout.write(`  skip ${entry}: this Node has no enableCompileCache\n`);
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

if (failures.length) {
  console.error(`\n${failures.length} failed:\n  ${failures.join('\n  ')}`);
  process.exit(1);
}
console.log('\ncompile cache: all checks passed');
