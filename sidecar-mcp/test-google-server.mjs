#!/usr/bin/env node
// Offline contract test for the built-in `google` MCP server.
//
//   node sidecar-mcp/test-google-server.mjs
//
// Needs no Google account: it only drives the JSON-RPC handshake and inspects
// the advertised tool surface. What it guards is exactly what breaks silently
// when the three product groups share one server:
//   - a name collision between groups (Drive and Gmail both define `search` and
//     `delete`, so an unprefixed merge would drop one of them without erroring),
//   - a tool that lost its `account` argument and so can't be pointed at a
//     specific connected account,
//   - anything printed to stdout that isn't a JSON-RPC frame, which corrupts the
//     protocol stream for the host,
//   - a tool call that reaches Google anywhere but through Puppeteer's proxy,
//     or carries a token itself (the server holds no access token, refresh
//     token or client secret; the proxy adds the token app-side).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const SERVER = join(dirname(fileURLToPath(import.meta.url)), 'google.mjs');
const GROUPS = { drive_: 15, sheets_: 4, mail_: 15, cal_: 9 };

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

/** Send the frames, collect stdout, resolve with parsed frames + raw noise. */
function drive(frames, env = {}) {
  return new Promise((resolve, reject) => {
    // Empty GOOGLE_ACCOUNTS: the server must still advertise its tools; only the
    // handlers need credentials.
    const child = spawn(process.execPath, [SERVER], {
      env: { ...process.env, GOOGLE_ACCOUNTS: '[]', PUPPETEER_PROXY_URL: '', PUPPETEER_PROXY_TOKEN: '', ...env },
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    let out = '';
    let err = '';
    child.stdout.on('data', (d) => (out += d));
    child.stderr.on('data', (d) => (err += d));
    child.on('error', reject);
    child.on('close', () => {
      const lines = out.split('\n').filter((l) => l.trim());
      const parsed = [];
      const noise = [];
      for (const line of lines) {
        try {
          parsed.push(JSON.parse(line));
        } catch {
          noise.push(line);
        }
      }
      resolve({ parsed, noise, stderr: err });
    });
    for (const f of frames) child.stdin.write(`${JSON.stringify(f)}\n`);
    // Closing stdin right away also checks that calls still in flight answer.
    child.stdin.end();
  });
}

const { parsed, noise, stderr } = await drive([
  { jsonrpc: '2.0', id: 1, method: 'initialize', params: {} },
  { jsonrpc: '2.0', id: 2, method: 'tools/list' },
]);

const init = parsed.find((m) => m.id === 1);
const list = parsed.find((m) => m.id === 2);

check(noise.length === 0, `stdout carries only JSON-RPC frames${noise.length ? ` (saw: ${noise[0].slice(0, 60)})` : ''}`);
check(!!init && init.result.serverInfo.name === 'google', 'initialize reports serverInfo.name = "google"');

const tools = (list && list.result && list.result.tools) || [];
const names = tools.map((t) => t.name);
const expected = Object.values(GROUPS).reduce((a, b) => a + b, 0) + 1; // + list_accounts
check(names.length === expected, `advertises ${expected} tools (got ${names.length})`);

const dupes = names.filter((n, i) => names.indexOf(n) !== i);
check(dupes.length === 0, `no duplicate tool names${dupes.length ? ` (got ${[...new Set(dupes)].join(', ')})` : ''}`);

for (const [prefix, count] of Object.entries(GROUPS)) {
  const got = names.filter((n) => n.startsWith(prefix)).length;
  check(got === count, `group ${prefix}* has ${count} tools (got ${got})`);
}

check(names.includes('list_accounts'), 'list_accounts is present (shared across groups)');

const missingAccount = tools.filter(
  (t) => t.name !== 'list_accounts' && !(t.inputSchema && t.inputSchema.properties && t.inputSchema.properties.account),
);
check(missingAccount.length === 0, `every tool takes an \`account\` argument${missingAccount.length ? ` (missing on ${missingAccount.map((t) => t.name).join(', ')})` : ''}`);

const undescribed = tools.filter((t) => !t.description || t.description.length < 20);
check(undescribed.length === 0, `every tool has a usable description${undescribed.length ? ` (thin: ${undescribed.map((t) => t.name).join(', ')})` : ''}`);

// The whole point of the merge is that these stayed distinguishable.
for (const n of ['drive_search', 'mail_search', 'drive_delete', 'mail_delete', 'cal_delete_event']) {
  check(names.includes(n), `collision-prone tool kept its own name: ${n}`);
}

// Calendar writes must default to NOT emailing attendees (see calendar.mjs).
for (const n of ['cal_create_event', 'cal_update_event', 'cal_delete_event', 'cal_respond_event']) {
  const t = tools.find((x) => x.name === n);
  const notify = t && t.inputSchema.properties.notify;
  check(!!notify && /defaults to false/i.test(notify.description || ''), `${n} documents notify=false as the default`);
}

// With an account but no proxy, a call fails closed with a proxy error.
{
  const { parsed: frames } = await drive(
    [
      { jsonrpc: '2.0', id: 1, method: 'initialize', params: {} },
      { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'drive_list', arguments: {} } },
    ],
    { GOOGLE_ACCOUNTS: JSON.stringify([{ label: 'A', email: 'a@x', default: true }]) },
  );
  const r = frames.find((m) => m.id === 2);
  const text = (r && r.result && r.result.content && r.result.content[0].text) || '';
  check(!!r && r.result.isError && /proxy/i.test(text), `a call without the proxy fails closed (got: ${text.slice(0, 80)})`);
}

// Tools that touch local files only accept paths inside the project or
// ~/Downloads (symlinks followed), never HOME dot-folders or ~/Library. A refused
// path fails before any Google call; an accepted one gets as far as the proxy.
{
  const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'google-paths-')));
  const home = join(tmp, 'home');
  const proj = join(tmp, 'proj');
  const outside = join(tmp, 'outside');
  for (const d of [join(home, 'Downloads'), join(home, '.ssh'), join(home, 'Library', 'LaunchAgents'), proj, outside]) {
    mkdirSync(d, { recursive: true });
  }
  writeFileSync(join(home, '.ssh', 'id_ed25519'), 'secret');
  writeFileSync(join(proj, 'notes.txt'), 'hi');
  symlinkSync(outside, join(proj, 'link'));
  symlinkSync(join(outside, 'planted.txt'), join(proj, 'dangling'));

  const cases = [
    ['drive_download', { file_id: 'f', dest_path: join(outside, 'x.txt') }, false, 'download outside the project'],
    ['drive_download', { file_id: 'f', dest_path: join(`${proj}-evil`, 'x.txt') }, false, 'download into a sibling sharing the root prefix'],
    ['drive_download', { file_id: 'f', dest_path: `${proj}/../outside/x.txt` }, false, 'download escaping with ..'],
    ['drive_download', { file_id: 'f', dest_path: join(proj, 'link', 'x.txt') }, false, 'download through a symlink out of the project'],
    ['drive_download', { file_id: 'f', dest_path: join(proj, 'dangling') }, false, 'download onto a dangling symlink'],
    ['drive_download', { file_id: 'f', dest_path: join(home, '.ssh', 'authorized_keys') }, false, 'download into ~/.ssh'],
    ['drive_upload', { local_path: join(home, '.ssh', 'id_ed25519') }, false, 'upload of ~/.ssh/id_ed25519'],
    ['mail_download_attachment', { message_id: 'm', dest_path: join(home, 'Library', 'LaunchAgents', 'x.plist') }, false, 'attachment into ~/Library/LaunchAgents'],
    ['mail_download_attachments', { message_id: 'm', dest_dir: join(outside, 'made', 'sub') }, false, 'attachments into a new dir outside'],
    ['drive_download', { file_id: 'f', dest_path: join(proj, 'sub', 'x.txt') }, true, 'download inside the project'],
    ['drive_download', { file_id: 'f', dest_path: join(home, 'Downloads', 'x.pdf') }, true, 'download into ~/Downloads'],
    ['drive_upload', { local_path: join(proj, 'notes.txt') }, true, 'upload of a project file'],
    ['mail_download_attachments', { message_id: 'm', dest_dir: join(proj, 'attachments') }, true, 'attachments into the project'],
  ];
  const { parsed: frames } = await drive(
    [
      { jsonrpc: '2.0', id: 1, method: 'initialize', params: {} },
      ...cases.map(([name, args], i) => ({ jsonrpc: '2.0', id: 10 + i, method: 'tools/call', params: { name, arguments: args } })),
    ],
    {
      // os.homedir() reads USERPROFILE on Windows.
      HOME: home,
      USERPROFILE: home,
      PUPPETEER_PROJECT_PATH: proj,
      GOOGLE_ACCOUNTS: JSON.stringify([{ label: 'A', email: 'a@x', default: true }]),
    },
  );
  cases.forEach(([, , allowed, label], i) => {
    const r = frames.find((m) => m.id === 10 + i);
    const text = (r && r.result && r.result.content && r.result.content[0].text) || '';
    const reachedProxy = /proxy/i.test(text);
    check(allowed ? reachedProxy : !reachedProxy && /refus/i.test(text), `${allowed ? 'accepts' : 'refuses'} ${label} (got: ${text.slice(0, 80)})`);
  });
  // Even with HOME itself as the project, its dot-folders and ~/Library stay off limits.
  const homeCases = [
    [join(home, '.ssh', 'authorized_keys'), /~\/\.ssh/],
    [join(home, 'LIBRARY', 'LaunchAgents', 'x.plist'), /~\/library/i],
    [join(home, 'Documents', 'x.txt'), /proxy/i],
  ];
  const { parsed: homeFrames } = await drive(
    [
      { jsonrpc: '2.0', id: 1, method: 'initialize', params: {} },
      ...homeCases.map(([dest], i) => ({ jsonrpc: '2.0', id: 10 + i, method: 'tools/call', params: { name: 'drive_download', arguments: { file_id: 'f', dest_path: dest } } })),
    ],
    { HOME: home, USERPROFILE: home, PUPPETEER_PROJECT_PATH: home, GOOGLE_ACCOUNTS: JSON.stringify([{ label: 'A', email: 'a@x', default: true }]) },
  );
  homeCases.forEach(([dest, want], i) => {
    const r = homeFrames.find((m) => m.id === 10 + i);
    const text = (r && r.result && r.result.content && r.result.content[0].text) || '';
    check(want.test(text), `project = HOME: ${dest.slice(home.length)} → ${want} (got: ${text.slice(0, 80)})`);
  });
  check(!existsSync(join(outside, 'made')), 'a refused dest_dir is not created');
  check(!existsSync(join(outside, 'planted.txt')), 'nothing written through the dangling symlink');
  rmSync(tmp, { recursive: true, force: true });
}

/** A fake Puppeteer proxy: records requests, answers each with `reply(req, n)`
 *  ({status, body}) after `delayMs`. */
async function fakeProxy(reply, delayMs = 0) {
  const requests = [];
  const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (d) => (body += d));
    req.on('end', () => {
      requests.push({ method: req.method, url: req.url, headers: req.headers, body });
      const r = reply(req, requests.length);
      setTimeout(() => res.writeHead(r.status, { 'content-type': r.type || 'application/json' }).end(r.body), delayMs);
    });
  });
  await new Promise((res) => server.listen(0, '127.0.0.1', res));
  const url = `http://127.0.0.1:${server.address().port}`;
  return { url, requests, close: () => new Promise((res) => server.close(res)) };
}

// The host closes stdin when the run ends; a call still waiting on the proxy
// must answer before the server exits, not be dropped.
{
  const proxy = await fakeProxy(() => ({ status: 403, type: 'text/plain', body: 'Puppeteer proxy: slow proxy' }), 300);
  const child = spawn(process.execPath, [SERVER], {
    env: {
      ...process.env,
      GOOGLE_ACCOUNTS: JSON.stringify([{ label: 'A', email: 'a@x', default: true }]),
      PUPPETEER_PROXY_URL: proxy.url,
      PUPPETEER_PROXY_TOKEN: 'cred-FIXTURE',
    },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  let out = '';
  child.stdout.on('data', (d) => (out += d));
  child.stdin.end(`${JSON.stringify({ jsonrpc: '2.0', id: 7, method: 'tools/call', params: { name: 'drive_list', arguments: {} } })}\n`);
  await new Promise((res) => child.on('close', res));
  await proxy.close();
  const r = out.split('\n').filter(Boolean).map((l) => JSON.parse(l)).find((m) => m.id === 7);
  const text = (r && r.result && r.result.content && r.result.content[0].text) || '';
  check(/slow proxy/.test(text), `a call in flight when stdin closes still answers (got: ${text.slice(0, 80) || 'no reply'})`);
}

// A call goes to the proxy as `/google/<host>/<path>` with the run's credential
// and the account (encoded), never with a token of its own; a 401 is retried
// once asking for a fresh token. Calendar's direct DELETE goes the same way.
{
  let drives = 0;
  // The first Drive call gets a 401 (the two tools run at once, in any order).
  const proxy = await fakeProxy((req) => (req.url.includes('/drive/') && ++drives === 1 ? { status: 401, body: '{}' } : { status: 200, body: '{"files":[]}' }));
  const accounts = [{ label: '仕事 A', email: 'a@x', default: true }, { label: 'B', email: 'b@x' }];
  const { parsed: frames } = await drive(
    [
      { jsonrpc: '2.0', id: 1, method: 'initialize', params: {} },
      { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'drive_list', arguments: {} } },
      { jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'cal_delete_event', arguments: { event_id: 'e1', account: 'b@x' } } },
    ],
    { GOOGLE_ACCOUNTS: JSON.stringify(accounts), PUPPETEER_PROXY_URL: `${proxy.url}/`, PUPPETEER_PROXY_TOKEN: 'cred-FIXTURE' },
  );
  await proxy.close();
  const reqs = proxy.requests;
  const driveReqs = reqs.filter((q) => q.url.includes('/drive/'));
  const del = reqs.find((q) => q.method === 'DELETE');
  const r2 = frames.find((m) => m.id === 2);
  check(!!r2 && !r2.result.isError, `drive_list works through the proxy (got: ${JSON.stringify(r2 && r2.result).slice(0, 80)})`);
  check(reqs.length === 3 && driveReqs.length === 2, `three proxy requests, two for Drive (got ${reqs.length})`);
  check(driveReqs[0] && driveReqs[0].url.startsWith('/google/www.googleapis.com/drive/v3/files?'), `the Google host and path ride under /google (got: ${driveReqs[0] && driveReqs[0].url})`);
  check(reqs.every((q) => q.headers['x-puppeteer-proxy'] === 'cred-FIXTURE'), 'every call presents the run credential');
  check(reqs.every((q) => !q.headers.authorization), 'the server sends no token of its own');
  check(driveReqs[0] && driveReqs[0].headers['x-puppeteer-google-account'] === encodeURIComponent('仕事 A') && !driveReqs[0].headers['x-puppeteer-refresh'], 'the default account, encoded');
  check(driveReqs[1] && driveReqs[1].headers['x-puppeteer-refresh'] === '1', 'a 401 is retried once with a fresh token');
  check(!!del && del.url.startsWith('/google/www.googleapis.com/calendar/v3/calendars/') && del.headers['x-puppeteer-google-account'] === 'B', `calendar's DELETE goes through the proxy as the picked account (got: ${del && del.url})`);
}

// Ids from the model (or a mail it read) go into the URL path: one carrying
// `/../` must stay a single encoded segment, never re-target another endpoint.
{
  const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'google-ids-')));
  writeFileSync(join(tmp, 'up.txt'), 'hi');
  // lib/google.mjs reads GOOGLE_ACCOUNTS when first imported, just below.
  Object.assign(process.env, {
    GOOGLE_ACCOUNTS: JSON.stringify([{ label: 'A', email: 'a@x', default: true }]),
    PUPPETEER_PROXY_URL: 'http://127.0.0.1:9',
    PUPPETEER_PROXY_TOKEN: 'cred-FIXTURE',
    PUPPETEER_PROJECT_PATH: tmp,
  });
  const EVIL = 'ID/../x';
  const body = {
    id: EVIL,
    threadId: EVIL,
    name: 'n',
    mimeType: 'text/plain',
    parents: [EVIL],
    messages: [{ id: EVIL }],
    payload: { headers: [], parts: [{ partId: '1', filename: 'a.txt', mimeType: 'text/plain', body: { attachmentId: EVIL, size: 1 } }] },
    data: 'aGk',
  };
  const urls = [];
  let current = '';
  const realFetch = globalThis.fetch;
  globalThis.fetch = async (url) => {
    urls.push({ tool: current, url: String(url) });
    return new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
  };
  const groups = {
    drive_: (await import('./lib/google/drive.mjs')).tools,
    mail_: (await import('./lib/google/mail.mjs')).tools,
  };
  const args = {
    file_id: EVIL, message_id: EVIL, thread_id: EVIL, permission_id: EVIL, attachment_id: EVIL, new_parent_id: 'p',
    name: 'n', content: 'c', role: 'reader', type: 'anyone', email: 'a@x', to: 'a@x', subject: 's', body: 'b',
    add_label_ids: ['L'], read: true, local_path: join(tmp, 'up.txt'), dest_path: join(tmp, 'out.txt'), dest_dir: join(tmp, 'out'),
  };
  for (const [prefix, tools] of Object.entries(groups)) {
    for (const [name, tool] of Object.entries(tools)) {
      current = `${prefix}${name}`;
      await Promise.resolve().then(() => tool.handler({ ...args })).catch(() => {});
    }
  }
  globalThis.fetch = realFetch;
  const raw = urls.filter((u) => u.url.split('?')[0].includes(EVIL));
  check(raw.length === 0, `ids are encoded in URL paths${raw.length ? ` (raw in: ${[...new Set(raw.map((u) => u.tool))].join(', ')})` : ''}`);
  check(urls.some((u) => u.url.includes(encodeURIComponent(EVIL))), 'the id still reaches the URL, encoded');
  rmSync(tmp, { recursive: true, force: true });
}

// A 403 for a missing OAuth scope ends with a re-auth hint (once, calendar
// tools included); any other error keeps Google's text unchanged.
{
  const SCOPE_403 = JSON.stringify({
    error: {
      code: 403,
      message: 'Request had insufficient authentication scopes.',
      errors: [{ reason: 'insufficientPermissions' }],
      status: 'PERMISSION_DENIED',
      details: [{ '@type': 'type.googleapis.com/google.rpc.ErrorInfo', reason: 'ACCESS_TOKEN_SCOPE_INSUFFICIENT' }],
    },
  });
  const replies = {
    S: { status: 403, body: SCOPE_403 },
    F: { status: 403, body: '{"error":{"code":403,"message":"The user does not have sufficient permissions for file x.","errors":[{"reason":"insufficientFilePermissions"}]}}' },
    N: { status: 404, body: '{"error":{"code":404,"message":"File not found"}}' },
    C: { status: 403, body: SCOPE_403 },
  };
  const proxy = await fakeProxy((req) => replies[req.headers['x-puppeteer-google-account']] || { status: 500, body: 'unexpected account' });
  const accounts = ['S', 'F', 'N', 'C'].map((label) => ({ label, email: `${label.toLowerCase()}@x`, default: label === 'S' }));
  const call = (id, name, account) => ({ jsonrpc: '2.0', id, method: 'tools/call', params: { name, arguments: account ? { account } : {} } });
  const { parsed: frames } = await drive(
    [{ jsonrpc: '2.0', id: 1, method: 'initialize', params: {} }, call(2, 'drive_list'), call(3, 'drive_list', 'F'), call(4, 'drive_list', 'N'), call(5, 'cal_list_events', 'C')],
    { GOOGLE_ACCOUNTS: JSON.stringify(accounts), PUPPETEER_PROXY_URL: proxy.url, PUPPETEER_PROXY_TOKEN: 'cred-FIXTURE' },
  );
  await proxy.close();
  const res = (id) => (frames.find((m) => m.id === id) || {}).result || {};
  const text = (id) => (res(id).content && res(id).content[0].text) || '';
  const hints = (id) => text(id).split('\nHint:').length - 1;
  check(res(2).isError && hints(2) === 1 && /Validate/.test(text(2)), `a missing-scope 403 carries the re-auth hint (got: ${text(2).slice(-120)})`);
  check(/→ 403: .*insufficient authentication scopes/.test(text(2)), 'the hinted error keeps Google\'s status and message');
  check(res(3).isError && /→ 403:/.test(text(3)) && hints(3) === 0, `a file-permission 403 gets no hint (got: ${text(3).slice(-80)})`);
  check(res(4).isError && /→ 404:/.test(text(4)) && hints(4) === 0, `a 404 is unchanged (got: ${text(4).slice(-80)})`);
  check(res(5).isError && hints(5) === 1, `a calendar tool's missing-scope 403 carries exactly one hint (got ${hints(5)})`);
}

if (failures.length) {
  process.stderr.write(`\n${failures.length} check(s) failed.\n`);
  if (stderr.trim()) process.stderr.write(`server stderr:\n${stderr}\n`);
  process.exit(1);
}
process.stdout.write(`\nAll checks passed (${names.length} tools).\n`);
