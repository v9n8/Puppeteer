#!/usr/bin/env node
// `session_read` of the built-in `puppeteer` MCP server on a side chat: the
// calling session (PUPPETEER_RUN_ID) reads its own side chats, and only their
// own turns (from byte `runs.side_from`), never the history copied from the
// main session. Any other caller (a sibling side chat, a worker, another
// session, no caller) reads it as a missing session, and every other tool
// still hides side chats.
//
// Builds a throwaway DB from every real migration, then drives `index.mjs`
// over stdio. No network.
//
// Usage: node sidecar-mcp/test-side-chat-read.mjs

import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { readLogFrom, readSideChatTranscript } from './lib/side-chat-read.mjs';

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

const appData = mkdtempSync(join(tmpdir(), 'puppeteer-side-chat-read-'));
const runsDir = join(appData, 'runs');
mkdirSync(runsDir);
const dbPath = join(appData, 'data.db');
const db = new DatabaseSync(dbPath);
for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) {
  db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'));
}
db.exec(`INSERT INTO projects (id, name, path, created_at) VALUES
  ('p1', 'one', '${join(appData, 'p1')}', '${T0}'), ('p2', 'two', '${join(appData, 'p2')}', '${T0}')`);

const user = (text) => JSON.stringify({ type: 'user', message: { role: 'user', content: text } });
const answer = (text, id) => JSON.stringify({ type: 'assistant', message: { ...(id ? { id } : {}), role: 'assistant', content: [{ type: 'text', text }] } });
// The history a side chat starts with: copied from its main session, multibyte text included.
const copied = Array.from({ length: 3 }, (_, k) => `${user(`Tiếng Việt copied-${k}`)}\n`).join('');
const own = Array.from({ length: 6 }, (_, i) => `${i % 2 ? answer(`own-${i}`) : user(`own-${i}`)}\n`).join('');
const addRun = (id, project, { sideOf = null, sideFrom = null, log = null, transcript = null } = {}) => {
  if (log != null) writeFileSync(join(runsDir, `${id}.log`), log);
  db.prepare(
    `INSERT INTO runs (id, project_id, type, title, created_at, status, transcript_path, side_of_run_id, side_from)
     VALUES (?, ?, 'session', ?, ?, 'done', ?, ?, ?)`,
  ).run(id, project, `Title ${id}`, T0, transcript, sideOf, sideFrom);
};
addRun('mine', 'p1', { log: copied });
addRun('aside', 'p1', { sideOf: 'mine', sideFrom: Buffer.byteLength(copied), log: copied + own });
// Codex: the run log as sidecar-codex writes it, a thinking-only record included.
const cxCopied = `${user('Tiếng Việt copied-cx')}\n${answer('copied-cx-answer', 'codex-n-0')}\n`;
const cxOwn = [
  user('cx-own-question'),
  JSON.stringify({ type: 'assistant', message: { id: 'codex-n-1', role: 'assistant', content: [{ type: 'thinking', thinking: 'hmm' }] } }),
  answer('cx-own-answer', 'codex-n-1'),
].join('\n');
addRun('cxside', 'p1', { sideOf: 'mine', sideFrom: Buffer.byteLength(cxCopied), log: cxCopied + cxOwn });
// `side_from` inside a record: that record is cut off, the next ones are read.
const midLog = `${user('copied-mid')}\n${user('partial-mid')}\n${user('after-mid')}\n`;
addRun('mid', 'p1', { sideOf: 'mine', sideFrom: Buffer.byteLength(`${user('copied-mid')}\n`) + 5, log: midLog });
addRun('closed', 'p1', { sideOf: 'mine', sideFrom: Buffer.byteLength(copied), log: copied + own });
db.exec(`UPDATE runs SET archived_at = '${T0}' WHERE id = 'closed'`);
addRun('gone', 'p1', { sideOf: 'mine', sideFrom: Buffer.byteLength(copied), log: copied + own });
db.exec(`UPDATE runs SET deleted_at = '${T0}' WHERE id = 'gone'`);
// No run log, but a transcript of the main session: never read in its place.
const leak = join(appData, 'leak.jsonl');
writeFileSync(leak, `${user('leak-main-history')}\n`);
addRun('nolog', 'p1', { sideOf: 'mine', sideFrom: 0, transcript: leak });
addRun('sib', 'p1', { sideOf: 'mine', sideFrom: Buffer.byteLength(copied), log: copied + own });
addRun('w1', 'p1', { log: own });
db.exec("UPDATE runs SET conductor_run_id = 'mine' WHERE id = 'w1'");
// Unnamed side chats (SE-60 leaves the title empty): of a named main session, and of an unnamed one.
addRun('unnamed', 'p1', { sideOf: 'mine', sideFrom: Buffer.byteLength(copied), log: copied + own });
addRun('bare', 'p1', { log: copied });
addRun('bareside', 'p1', { sideOf: 'bare', sideFrom: Buffer.byteLength(copied), log: copied + own });
db.exec("UPDATE runs SET title = NULL WHERE id IN ('unnamed', 'bare', 'bareside')");
addRun('theirs', 'p2', { log: copied });
addRun('tside', 'p2', { sideOf: 'theirs', sideFrom: Buffer.byteLength(copied), log: copied + own });

// ---- Drive the server -------------------------------------------------------------

function drive(calls, env = {}) {
  return new Promise((resolve, reject) => {
    const base = { ...process.env, PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUNS_DIR: runsDir };
    delete base.PUPPETEER_RUN_ID;
    const child = spawn(process.execPath, [SERVER], { env: { ...base, ...env }, stdio: ['pipe', 'pipe', 'pipe'] });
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
    calls.forEach(([, name, args], i) => {
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: i + 1, method: 'tools/call', params: { name, arguments: args } })}\n`);
    });
    child.stdin.end();
  });
}
const call = (label, name, args) => [label, name, args];
const text = (reply) => reply?.result?.content?.[0]?.text ?? '';
const ok = (reply) => reply?.result && !reply.result.isError;
const refused = (reply, re) => reply?.result?.isError === true && re.test(text(reply));
const ownTurns = (t) => Array.from({ length: 6 }, (_, i) => `own-${i}`).every((s) => t.includes(s));

// The calling session reads its own side chats: their own turns only.
let out = await drive(
  [
    call('aside', 'session_read', { run_id: 'aside' }),
    call('cxside', 'session_read', { run_id: 'cxside' }),
    call('mid', 'session_read', { run_id: 'mid' }),
    call('closed', 'session_read', { run_id: 'closed' }),
    call('nolog', 'session_read', { run_id: 'nolog' }),
  ],
  { PUPPETEER_RUN_ID: 'mine' },
);
const aside = text(out.aside);
check(ok(out.aside) && aside.startsWith('# Title aside — side chat'), 'own side chat: reads, marked as a side chat');
check(ownTurns(aside) && !aside.includes('copied-'), 'own side chat: its own turns, not the copied history');
const cx = text(out.cxside);
check(ok(out.cxside) && cx.includes('cx-own-question') && cx.includes('cx-own-answer') && !cx.includes('copied-cx'), 'codex side chat: its own turns only');
const mid = text(out.mid);
check(ok(out.mid) && mid.includes('after-mid') && !mid.includes('partial-mid') && !mid.includes('copied-mid'), 'side_from inside a record: the cut record is left out');
check(ok(out.closed) && ownTurns(text(out.closed)), 'a closed side chat still reads');
check(text(out.nolog) === 'No transcript available for run nolog.', 'no run log: no transcript, no other source');
check(!text(out.nolog).includes('leak-main-history'), 'no run log: the transcript path is never read');

// An unnamed side chat is named after its main session, as "Keep as session" names it;
// with no main title either, the engine/type fallback, still marked as a side chat.
out = await drive([call('unnamed', 'session_read', { run_id: 'unnamed' })], { PUPPETEER_RUN_ID: 'mine' });
check(ok(out.unnamed) && text(out.unnamed).startsWith('# Title mine (side chat)\n') && ownTurns(text(out.unnamed)), 'unnamed side chat: named after its main session');
out = await drive([call('bareside', 'session_read', { run_id: 'bareside' })], { PUPPETEER_RUN_ID: 'bare' });
check(ok(out.bareside) && text(out.bareside).startsWith('# claude session — side chat\n'), 'unnamed side chat of an unnamed session: the engine/type fallback');

// Paging counts its own turns only.
out = await drive(
  [
    call('tail', 'session_read', { run_id: 'aside', tail: true, max_chars: 500 }),
    call('head', 'session_read', { run_id: 'aside', from_turn: 0, max_chars: 500 }),
  ],
  { PUPPETEER_RUN_ID: 'mine' },
);
check(ok(out.tail) && /_turns \d+–5 of 6_/.test(text(out.tail)) && text(out.tail).includes('own-5'), 'tail: the newest own turns, counted over its own turns');
check(ok(out.head) && /_turns 0–\d+ of 6_/.test(text(out.head)) && /### user\nown-0/.test(text(out.head)), 'head: from_turn 0 is its first own turn');

// Every other caller reads it as a missing session, with the same message.
const refusals = [
  ['sibling side chat', 'sib', 'aside'],
  ['worker of the session', 'w1', 'aside'],
  ['the side chat itself', 'aside', 'aside'],
  ['another project', 'theirs', 'aside'],
  ['the session on a trashed side chat', 'mine', 'gone'],
  ["the session on another project's side chat", 'mine', 'tside'],
];
for (const [label, caller, id] of refusals) {
  out = await drive([call('r', 'session_read', { run_id: id })], { PUPPETEER_RUN_ID: caller });
  check(text(out.r) === `No session ${id} in this project.`, `refused: ${label}`);
}
out = await drive([call('r', 'session_read', { run_id: 'aside' })], { PUPPETEER_RUN_ID: '' });
check(text(out.r) === 'No session aside in this project.', 'refused: empty caller');
out = await drive([call('r', 'session_read', { run_id: 'aside' })]);
check(text(out.r) === 'No session aside in this project.', 'refused: no caller');
out = await drive([call('r', 'session_read', { run_id: 'aside' })], { PUPPETEER_RUN_ID: 'mine', PUPPETEER_PROJECT_ID: 'p2' });
check(text(out.r) === 'No session aside in this project.', 'refused: the caller is in another project');

// Every other tool still hides side chats, even from their own session.
out = await drive(
  [
    call('recent', 'sessions_recent', {}),
    call('search', 'sessions_search', { query: 'own-3' }),
    call('flag', 'session_flag_set', { run_id: 'aside', flag: '' }),
    call('archive', 'session_archive', { run_id: 'aside' }),
  ],
  { PUPPETEER_RUN_ID: 'mine' },
);
check(ok(out.recent) && !text(out.recent).includes('[aside]'), 'sessions_recent: no side chat');
check(!text(out.search).includes('[aside]'), 'sessions_search: no side chat');
check(refused(out.flag, /No session aside in this project/), 'session_flag_set: a side chat reads as missing');
check(refused(out.archive, /No session aside in this project/), 'session_archive: a side chat reads as missing');

// Kept as a session: it reads like any session, the whole log.
db.exec("UPDATE runs SET side_of_run_id = NULL, side_from = NULL WHERE id = 'aside'");
out = await drive([call('kept', 'session_read', { run_id: 'aside' })], { PUPPETEER_RUN_ID: 'w1' });
check(ok(out.kept) && text(out.kept).startsWith('# Title aside\n') && text(out.kept).includes('copied-0') && ownTurns(text(out.kept)), 'kept: reads as a session, whole log');

// ---- The byte cut -------------------------------------------------------------------

const cutFile = join(appData, 'cut.log');
const lines = `${user('đầu-a')}\n${user('b')}\n`;
writeFileSync(cutFile, lines);
const firstLen = Buffer.byteLength(`${user('đầu-a')}\n`);
check(readLogFrom(cutFile, 0)?.toString('utf8') === lines, 'cut at 0: the whole log');
check(readLogFrom(cutFile, firstLen)?.toString('utf8') === `${user('b')}\n`, 'cut on a line start: from that line');
check(readLogFrom(cutFile, 3)?.toString('utf8') === `${user('b')}\n`, 'cut inside a line: from the next line');
check(readLogFrom(cutFile, Buffer.byteLength(lines)) === null, 'cut at the end: nothing');
check(readLogFrom(cutFile, Buffer.byteLength(lines) + 10) === null, 'cut past the end: nothing');
// `đ` is two bytes: a cut right after it is still inside the first line.
check(readLogFrom(cutFile, Buffer.byteLength(`{"type":"user","message":{"role":"user","content":"đ`))?.toString('utf8') === `${user('b')}\n`, 'cut after a multibyte char: the next line, decoded whole');
const t = readSideChatTranscript({ id: 'cut', side_from: firstLen }, null, { PUPPETEER_RUNS_DIR: appData });
check(t?.messages.length === 1 && t.messages[0].text === 'b', 'side chat transcript: parsed from the cut');
check(readSideChatTranscript({ id: 'missing', side_from: 0 }, null, { PUPPETEER_RUNS_DIR: appData }) === null, 'side chat transcript: a missing log is null');

db.close();
rmSync(appData, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} failure(s)\n`);
  process.exit(1);
}
process.stdout.write('\nall side-chat-read checks passed\n');
