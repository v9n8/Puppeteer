// Tolerant readers for Puppeteer run transcripts.
//
// Puppeteer persists each turn to two possible places:
//   1. the run's log `<run_id>.log` — NDJSON stream-json written by the
//      start/resume drain task (both engines), in the runs folder the app names in
//      PUPPETEER_RUNS_DIR, else in `<project>/.puppeteer/runs/`.
//   2. the shared transcript store the CLI / IDE also write (Claude JSONL under
//      ~/.claude/projects, Codex rollout JSONL) — cached per run in
//      `runs.transcript_path`.
// The shapes differ slightly, so `extractMessage` is deliberately permissive:
// it digs out {role, text} from whatever nesting a line uses and skips the rest.

import fs from 'node:fs';
import path from 'node:path';

/** Flatten a message `content` (string | block[]) into plain text. */
function blockText(content) {
  if (content == null) return '';
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  return content
    .map((b) => {
      if (typeof b === 'string') return b;
      if (!b || typeof b !== 'object') return '';
      if (b.type === 'text') return b.text || '';
      if (b.type === 'tool_use') {
        const input = b.input ? ` ${JSON.stringify(b.input).slice(0, 400)}` : '';
        return `[tool_use: ${b.name || '?'}${input}]`;
      }
      if (b.type === 'tool_result') {
        return `[tool_result] ${blockText(b.content)}`.trim();
      }
      if (typeof b.text === 'string') return b.text;
      return '';
    })
    .filter(Boolean)
    .join('\n');
}

/** Pull a {role, text} pair out of one parsed NDJSON line, or null. */
function extractMessage(obj) {
  if (!obj || typeof obj !== 'object') return null;
  const m = obj.message && typeof obj.message === 'object' ? obj.message : obj;
  const role = m.role || obj.role || obj.type || '';
  const content = m.content ?? obj.content ?? obj.text;
  const text = blockText(content).trim();
  if (!text) return null;
  // Skip bookkeeping-only entries with no conversational content.
  if (role === 'system' && text.length < 2) return null;
  return { role: String(role || 'unknown'), text };
}

/**
 * A Codex rollout's text record (`event_msg`): `{legacy, msg}`, else null. Older CLIs
 * write `user_message` / `agent_message`, newer ones `item_completed` message items;
 * tools and reasoning are left out. Mirrors `parse_codex_rollout` in the app's
 * src-tauri/src/commands/codex_sessions.rs.
 */
function rolloutText(obj) {
  const p = obj?.type === 'event_msg' ? obj.payload : null;
  if (!p || typeof p !== 'object') return null;
  if (p.type === 'user_message' || p.type === 'agent_message') {
    const text = typeof p.message === 'string' ? p.message.trim() : '';
    return { legacy: true, msg: text ? { role: p.type === 'user_message' ? 'user' : 'assistant', text } : null };
  }
  const kind = p.type === 'item_completed' ? p.item?.type : null;
  if (kind !== 'UserMessage' && kind !== 'AgentMessage') return null;
  const text = blockText(p.item.content).trim();
  return { legacy: false, msg: text ? { role: kind === 'UserMessage' ? 'user' : 'assistant', text } : null };
}

/** Parse an NDJSON transcript file into an ordered list of {role, text}. */
export function parseTranscript(raw) {
  const out = [];
  // Rollout text per turn (`task_started` opens one): a turn with the older events
  // keeps those, so a thread resumed across a CLI upgrade shows its text once.
  let turn = { legacy: [], items: [] };
  const flush = () => {
    out.push(...(turn.legacy.length ? turn.legacy : turn.items));
    turn = { legacy: [], items: [] };
  };
  for (const line of raw.split('\n')) {
    const s = line.trim();
    if (!s) continue;
    let obj;
    try {
      obj = JSON.parse(s);
    } catch {
      continue;
    }
    if (obj?.type === 'event_msg' && obj.payload?.type === 'task_started') flush();
    const rollout = rolloutText(obj);
    if (rollout) {
      if (rollout.msg) (rollout.legacy ? turn.legacy : turn.items).push(rollout.msg);
      continue;
    }
    const msg = extractMessage(obj);
    if (msg) out.push(msg);
  }
  flush();
  return out;
}

/**
 * The run's log: in the runs folder `env.PUPPETEER_RUNS_DIR` (absolute) when the
 * app sets it, else under `projectPath`; never in the other place.
 */
export function runLogPath(run, projectPath, env = process.env) {
  const runsDir = env.PUPPETEER_RUNS_DIR;
  if (runsDir && path.isAbsolute(runsDir)) return path.join(runsDir, `${run.id}.log`);
  return projectPath ? path.join(projectPath, '.puppeteer', 'runs', `${run.id}.log`) : null;
}

/**
 * Resolve and read a run's transcript. `projectPath` is the run's project dir
 * (from the joined `projects.path`). Returns {messages, source} or null.
 */
export function readRunTranscript(run, projectPath, env = process.env) {
  const candidates = [];
  const log = runLogPath(run, projectPath, env);
  if (log) candidates.push(log);
  if (run.transcript_path) candidates.push(run.transcript_path);
  for (const file of candidates) {
    try {
      if (file && fs.existsSync(file)) {
        const raw = fs.readFileSync(file, 'utf8');
        const messages = parseTranscript(raw);
        if (messages.length) return { messages, source: file };
      }
    } catch {
      // Unreadable candidate — try the next one.
    }
  }
  return null;
}

/** Render messages as a readable markdown transcript, capped at `maxChars`. */
export function renderTranscript(messages, maxChars = 8000) {
  const parts = messages.map((m) => `### ${m.role}\n${m.text}`);
  let text = parts.join('\n\n');
  if (text.length > maxChars) {
    text = `${text.slice(0, maxChars)}\n\n… [truncated, ${text.length - maxChars} more chars]`;
  }
  return text;
}

/**
 * One page of the transcript in whole turns (one `parseTranscript` entry each,
 * numbered from 0), so a page boundary does not move between calls.
 * Head: from `fromTurn` (default 0) onwards. Tail (`tail`): the turns just before
 * `fromTurn` (default: the end), newest kept. Each page names the next call.
 * Neither option: the plain `renderTranscript` output, as before paging existed.
 */
export function pageTranscript(messages, { tail = false, fromTurn, maxChars = 8000 } = {}) {
  if (!tail && fromTurn == null) return renderTranscript(messages, maxChars);
  const total = messages.length;
  const parts = messages.map((m) => `### ${m.role}\n${m.text}`);
  const end = fromTurn ?? (tail ? total : 0);
  const outOfRange = tail ? end <= 0 || end > total : end >= total;
  if (!Number.isInteger(end) || end < 0 || outOfRange) {
    return `No turns ${tail ? 'before' : 'from'} turn ${end} (transcript has ${total} turns).`;
  }
  let from = tail ? end - 1 : end;
  let to = from;
  let size = parts[from].length;
  const sep = 2; // the '\n\n' between turns
  if (tail) {
    while (from > 0 && size + sep + parts[from - 1].length <= maxChars) size += sep + parts[--from].length;
  } else {
    while (to < total - 1 && size + sep + parts[to + 1].length <= maxChars) size += sep + parts[++to].length;
  }
  let body = parts.slice(from, to + 1).join('\n\n');
  if (body.length > maxChars) {
    // A single turn longer than the cap: keep its newest text in tail mode.
    const cut = body.length - maxChars;
    body = tail
      ? `… [turn ${from} cut, ${cut} earlier chars]\n${body.slice(cut)}`
      : `${body.slice(0, maxChars)}\n… [turn ${from} cut, ${cut} more chars]`;
  }
  const lines = [`_turns ${from}–${to} of ${total}_`];
  if (tail && from > 0) lines.push(`… Earlier turns 0–${from - 1} omitted: continue with tail: true, from_turn: ${from}`);
  if (!tail && to < total - 1) lines.push(`… Turns ${to + 1}–${total - 1} remain: continue with from_turn: ${to + 1}`);
  return `${lines.join('\n')}\n\n${body}`;
}

/** Find the first match of `query` in the transcript and return a snippet. */
export function findSnippet(messages, query, window = 220) {
  const q = query.toLowerCase();
  for (const m of messages) {
    const idx = m.text.toLowerCase().indexOf(q);
    if (idx >= 0) {
      const start = Math.max(0, idx - window / 2);
      const end = Math.min(m.text.length, idx + query.length + window / 2);
      const snippet = m.text.slice(start, end).replace(/\s+/g, ' ').trim();
      return { role: m.role, snippet: `${start > 0 ? '…' : ''}${snippet}${end < m.text.length ? '…' : ''}` };
    }
  }
  return null;
}
