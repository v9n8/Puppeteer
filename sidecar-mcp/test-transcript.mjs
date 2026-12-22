#!/usr/bin/env node
// Where the built-in `puppeteer` MCP server reads a run's log (lib/transcript.mjs):
// in the runs folder the app names in PUPPETEER_RUNS_DIR, else in the project's
// `.puppeteer/runs`, and never in the other place. Temp folders only, no network.
//
// Also `pageTranscript`: the tail / from_turn pages of `session_read`.
//
// Usage: node sidecar-mcp/test-transcript.mjs

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pageTranscript, readRunTranscript, renderTranscript, runLogPath } from './lib/transcript.mjs';

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

const base = mkdtempSync(join(tmpdir(), 'puppeteer-transcript-'));
const write = (file, text) => {
  mkdirSync(join(file, '..'), { recursive: true });
  writeFileSync(file, text);
};
const line = (text) => `${JSON.stringify({ type: 'user', message: { role: 'user', content: text } })}\n`;

try {
  const project = join(base, 'proj');
  const runs = join(base, 'home', '.puppeteer-dev', 'runs');
  const run = { id: 'r1', transcript_path: null };
  const projectLog = join(project, '.puppeteer', 'runs', 'r1.log');
  const homeLog = join(runs, 'r1.log');

  check(runLogPath(run, project, { PUPPETEER_RUNS_DIR: runs }) === homeLog, 'the env folder names the log');
  check(runLogPath(run, project, {}) === projectLog, 'no env: the project\'s .puppeteer/runs, as before');
  check(runLogPath(run, project, { PUPPETEER_RUNS_DIR: 'runs' }) === projectLog, 'a relative env folder is ignored');
  check(runLogPath(run, null, {}) === null, 'no env, no project: no log');

  write(projectLog, line('from the project'));
  write(homeLog, line('from the home root'));
  const fromHome = readRunTranscript(run, project, { PUPPETEER_RUNS_DIR: runs });
  check(fromHome?.source === homeLog && fromHome.messages[0].text === 'from the home root', 'env: reads <runs>/<id>.log');
  const fromProject = readRunTranscript(run, project, {});
  check(fromProject?.source === projectLog && fromProject.messages[0].text === 'from the project', 'no env: reads the project\'s log');

  // Each place alone: the other layout's file is not read.
  rmSync(homeLog);
  check(readRunTranscript(run, project, { PUPPETEER_RUNS_DIR: runs }) === null, 'env: a log only in the project is not read');
  write(homeLog, line('from the home root'));
  rmSync(projectLog);
  check(readRunTranscript(run, project, {}) === null, 'no env: a log only in the home root is not read');

  // The cached transcript still comes after the run log.
  const transcript = join(base, 'claude', 's1.jsonl');
  write(transcript, line('from the transcript'));
  const viaTranscript = readRunTranscript({ id: 'r2', transcript_path: transcript }, project, { PUPPETEER_RUNS_DIR: runs });
  check(viaTranscript?.source === transcript, 'no run log: the cached transcript');
} finally {
  rmSync(base, { recursive: true, force: true });
}

// ---- pageTranscript: whole turns, numbered from 0 ------------------------------------

const msgs = Array.from({ length: 30 }, (_, i) => ({
  role: i % 2 ? 'assistant' : 'user',
  text: `turn-${i}-${'x'.repeat(40 + ((i * 37) % 120))}`,
}));
const turnsOf = (page) => {
  const m = /_turns (\d+)–(\d+) of (\d+)_/.exec(page);
  return m ? { from: Number(m[1]), to: Number(m[2]), total: Number(m[3]) } : null;
};
const seen = (page) => [...page.matchAll(/turn-(\d+)-/g)].map((m) => Number(m[1]));

check(pageTranscript(msgs, { maxChars: 600 }) === renderTranscript(msgs, 600), 'no tail, no from_turn: same as renderTranscript');

const last = pageTranscript(msgs, { tail: true, maxChars: 600 });
const lastTurns = turnsOf(last);
check(lastTurns?.to === 29 && lastTurns.total === 30 && lastTurns.from > 0, 'tail: ends at the newest turn');
check(seen(last).includes(29) && !seen(last).includes(0), 'tail: newest kept, oldest left out');
check(last.includes(`continue with tail: true, from_turn: ${lastTurns?.from}`), 'tail: names the next call');

// Walking every page covers each turn exactly once, both ways.
const walk = (opts, next) => {
  const order = [];
  let page = pageTranscript(msgs, opts);
  for (let guard = 0; guard < 100; guard += 1) {
    const t = turnsOf(page);
    if (!t) break;
    for (let i = t.from; i <= t.to; i += 1) order.push(i);
    const from = next(t);
    if (from == null) break;
    page = pageTranscript(msgs, { ...opts, fromTurn: from });
  }
  return order;
};
const tailOrder = walk({ tail: true, maxChars: 600 }, (t) => (t.from > 0 ? t.from : null));
check([...tailOrder].sort((a, b) => a - b).join() === msgs.map((_, i) => i).join(), 'tail pages: every turn once, no gap or overlap');
const headOrder = walk({ fromTurn: 0, maxChars: 600 }, (t) => (t.to < t.total - 1 ? t.to + 1 : null));
check(headOrder.join() === msgs.map((_, i) => i).join(), 'head pages: every turn once, in order');
const head = pageTranscript(msgs, { fromTurn: 0, maxChars: 600 });
check(head.includes(`continue with from_turn: ${(turnsOf(head)?.to ?? 0) + 1}`), 'head: names the next call');
const lastHead = pageTranscript(msgs, { fromTurn: 29, maxChars: 600 });
check(turnsOf(lastHead)?.from === 29 && !/continue with/.test(lastHead), 'head: the last page names no next call');

// One turn longer than the cap: tail keeps its end, head its start.
const big = [{ role: 'user', text: `START${'y'.repeat(2000)}END` }];
const bigTail = pageTranscript(big, { tail: true, maxChars: 500 });
check(bigTail.includes('END') && !bigTail.includes('START') && /cut/.test(bigTail), 'tail: an oversize turn keeps its end');
const bigHead = pageTranscript(big, { fromTurn: 0, maxChars: 500 });
check(bigHead.includes('START') && !bigHead.includes('END') && /cut/.test(bigHead), 'head: an oversize turn keeps its start');

// Out of range: an empty page with a note, not an error.
for (const [opts, label] of [
  [{ fromTurn: 30 }, 'head past the end'],
  [{ tail: true, fromTurn: 0 }, 'tail before the start'],
  [{ tail: true, fromTurn: 31 }, 'tail past the end'],
  [{ fromTurn: -1 }, 'negative'],
  [{ fromTurn: 1.5 }, 'not a whole number'],
]) {
  const page = pageTranscript(msgs, { ...opts, maxChars: 600 });
  check(!turnsOf(page) && seen(page).length === 0 && /\(transcript has 30 turns\)/.test(page), `out of range (${label}): empty page and a note`);
}

// ---- Codex: the sidecar's run log and the CLI's rollout -------------------------------

const codexBase = mkdtempSync(join(tmpdir(), 'puppeteer-transcript-codex-'));
try {
  // The run log as sidecar-codex writes it (main.mjs emitToolUse / emitToolResult and the
  // streamed text / thinking blocks): a thinking-only line has no text and is no turn.
  const rec = [];
  for (let i = 0; i < 6; i += 1) {
    rec.push({ type: 'user', message: { role: 'user', content: `question-${i} ${'q'.repeat(300)}` } });
    rec.push({ type: 'assistant', message: { id: `codex-n-${i}`, role: 'assistant', content: [{ type: 'thinking', thinking: 'hmm' }] } });
    rec.push({ type: 'assistant', message: { id: `codex-n-${i}`, role: 'assistant', content: [{ type: 'text', text: `answer-${i} ${'a'.repeat(300)}` }] } });
    rec.push({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: `c${i}`, name: 'Bash', input: { command: 'ls' } }] } });
    rec.push({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: `c${i}`, content: 'out', is_error: false }] } });
  }
  write(join(codexBase, 'runs', 'cx.log'), rec.map((r) => JSON.stringify(r)).join('\n'));
  const cx = readRunTranscript({ id: 'cx', transcript_path: null }, null, { PUPPETEER_RUNS_DIR: join(codexBase, 'runs') });
  check(cx?.messages.length === 24 && !cx.messages.some((m) => m.text === ''), 'codex run log: 4 turns per round, thinking-only lines skipped');
  const cxTail = pageTranscript(cx.messages, { tail: true, maxChars: 1000 });
  const cxTurns = turnsOf(cxTail);
  check(cxTurns?.to === 23 && /\[tool_result\] out/.test(cxTail) && /answer-5 /.test(cxTail) && !/question-0 /.test(cxTail), 'codex run log tail: the newest turns');
  const cxOlder = pageTranscript(cx.messages, { tail: true, fromTurn: cxTurns?.from, maxChars: 1000 });
  check(turnsOf(cxOlder)?.to === (cxTurns?.from ?? 0) - 1, 'codex run log tail + from_turn: the page right before');
  const cxHead = pageTranscript(cx.messages, { fromTurn: 0, maxChars: 1000 });
  check(/question-0 /.test(cxHead) && /continue with from_turn: \d+/.test(cxHead), 'codex run log head: the oldest turns and the next call');

  // The CLI's rollout (`transcript_path`), same shapes as the app's Rust parser
  // tests (commands/codex_sessions.rs ROLLOUT, codex_sessions/rollout_items.rs).
  const ev = (payload) => JSON.stringify({ type: 'event_msg', payload });
  const legacy = [
    JSON.stringify({ type: 'session_meta', payload: { cwd: '/proj', id: 'thread-1', model: 'gpt-x' } }),
    ev({ type: 'user_message', message: 'Build me a thing' }),
    ev({ type: 'agent_message', message: 'Sure' }),
    JSON.stringify({ type: 'response_item', payload: { type: 'function_call', name: 'shell', call_id: 'c1', arguments: '{"command":"ls"}' } }),
    JSON.stringify({ type: 'response_item', payload: { type: 'function_call_output', call_id: 'c1', output: 'file.txt' } }),
  ];
  const items = [
    ev({ type: 'task_started' }),
    JSON.stringify({ type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: '<environment_context>x</environment_context>' }] } }),
    ev({ type: 'item_completed', item: { type: 'UserMessage', content: [{ type: 'text', text: 'Fix the sync' }] } }),
    ev({ type: 'item_completed', item: { type: 'AgentMessage', content: [{ type: 'Text', text: 'Reading the repo first.' }], phase: 'commentary' } }),
    ev({ type: 'item_completed', item: { type: 'Reasoning', summary_text: [], raw_content: [] } }),
    ev({ type: 'item_completed', item: { type: 'AgentMessage', content: [{ type: 'Text', text: 'Done.' }], phase: 'final_answer' } }),
  ];
  const roll = (name, lines) => {
    const file = join(codexBase, `${name}.jsonl`);
    write(file, `${lines.join('\n')}\n`);
    return readRunTranscript({ id: `none-${name}`, transcript_path: file }, null, {})?.messages ?? [];
  };
  const pairs = (msgs) => msgs.map((m) => `${m.role}:${m.text}`);
  check(pairs(roll('legacy', legacy)).join('|') === 'user:Build me a thing|assistant:Sure', 'codex rollout (older CLI): user and agent messages');
  check(pairs(roll('items', items)).join('|') === 'user:Fix the sync|assistant:Reading the repo first.|assistant:Done.', 'codex rollout (newer CLI): message items');
  // A turn with the older text events keeps them; its items would add the text twice.
  const mixed = roll('mixed', [
    ev({ type: 'task_started' }),
    ev({ type: 'user_message', message: 'old question' }),
    ev({ type: 'item_completed', item: { type: 'UserMessage', content: [{ type: 'text', text: 'old question' }] } }),
    ev({ type: 'agent_message', message: 'old answer' }),
    ...items,
  ]);
  check(pairs(mixed).join('|') === 'user:old question|assistant:old answer|user:Fix the sync|assistant:Reading the repo first.|assistant:Done.', 'codex rollout: each turn once across a CLI upgrade');
  const many = roll('many', Array.from({ length: 20 }, (_, i) => [ev({ type: 'task_started' }), ev({ type: 'user_message', message: `ask-${i}` }), ev({ type: 'agent_message', message: `reply-${i}` })]).flat());
  const manyTail = pageTranscript(many, { tail: true, maxChars: 500 });
  check(turnsOf(manyTail)?.to === 39 && /reply-19/.test(manyTail) && !/ask-0\n/.test(manyTail), 'codex rollout tail: the newest turns');
} finally {
  rmSync(codexBase, { recursive: true, force: true });
}

if (failures.length) {
  process.stdout.write(`\n${failures.length} failed\n`);
  process.exit(1);
}
process.stdout.write('\nall passed\n');
