// `schedule_propose`: the agent drafts a schedule for the current project
// (migration 0007, src-tauri/src/schedules). It is a PROPOSAL only: written off
// (`enabled = 0`), marked `proposed = 1`, read-only `plan` mode, so the app
// never fires it until the user approves it in Schedules (`schedules::approve`)
// or saves it there and switches it on. A scheduled run has nobody watching it,
// so an agent never starts one (AWOG schedule-propose-tool.ts). The proposing
// Session (PUPPETEER_RUN_ID) is kept so the card links to it; the app hears the
// write from that Session's tool result (`runs::session_tool_watch`).
//
// Hidden while `orchestration.schedules` is off (group `schedules`,
// lib/feature-groups.mjs). `timing` is the JSON `schedules::Timing` reads.

import { randomUUID } from 'node:crypto';
import { db, requireProject, nowRfc3339 } from './store.mjs';

// Unreviewed proposals waiting at once, app-wide: past this they are noise.
export const MAX_PENDING_PROPOSALS = 10;
const MAX_INTERVAL_MINUTES = 7 * 24 * 60;
const TIME_RE = /^([01]\d|2[0-3]):[0-5]\d$/;
const ONCE_RE = /^\d{4}-\d{2}-\d{2}T([01]\d|2[0-3]):[0-5]\d$/;

const MAX_TIMES = 12;
// An interval from a fixed time starts again there every day, so it is at most a day.
const MAX_ANCHORED_MINUTES = 24 * 60;
const ENGINES = ['claude', 'codex'];

/**
 * The engine a proposal of `projectId` runs on: the Project's override, else the app
 * default, else claude. Same rule as `session_defaults::default_engine` for known values
 * (kept in step BY HAND). Unlike it, an unknown value anywhere is left NULL on purpose and
 * the engine is pinned at approval (`schedules::approve`), by the app's own rule.
 */
export function proposalEngine(d, projectId) {
  const row = d
    .prepare("SELECT (SELECT default_engine_override FROM projects WHERE id = ?) AS project, (SELECT value FROM settings WHERE key = 'default_engine') AS app")
    .get(projectId);
  const project = String(row?.project ?? '');
  if (project.trim()) return ENGINES.includes(project) ? project : null;
  const app = String(row?.app ?? '').trim() || 'claude';
  return ENGINES.includes(app) ? app : null;
}

/** `YYYY-MM-DDTHH:MM` on this machine's clock, or null for a date that does not exist (30 February). */
function onceDate(s) {
  if (!ONCE_RE.test(s)) return null;
  const [y, m, d, hh, mm] = s.split(/[-T:]/).map(Number);
  const date = new Date(y, m - 1, d, hh, mm);
  // Date rolls an impossible day over to the next month; the app refuses it, so the proposal could never run.
  return date.getFullYear() === y && date.getMonth() === m - 1 && date.getDate() === d ? date : null;
}

/**
 * The `timing` of a proposal from the tool's arguments; throws on a bad mix, and on one that
 * could never run (a past `once_at`, no weekday). `now` is the sidecar's clock (tests pass one).
 */
export function timingOf({ every_minutes, at, weekdays, once_at, anchor } = {}, now = new Date()) {
  const given = [every_minutes != null, at != null, once_at != null].filter(Boolean).length;
  if (given !== 1) throw new Error('Give exactly one timing: `every_minutes` (with optional `anchor`), `at` (with optional `weekdays`), or `once_at`.');
  if (weekdays != null && at == null) throw new Error('`weekdays` goes with `at`.');
  if (anchor != null && every_minutes == null) throw new Error('`anchor` goes with `every_minutes`.');
  if (every_minutes != null) {
    const n = Number(every_minutes);
    if (!Number.isInteger(n) || n < 1 || n > MAX_INTERVAL_MINUTES) {
      throw new Error(`\`every_minutes\` must be a whole number 1–${MAX_INTERVAL_MINUTES}.`);
    }
    if (anchor == null) return { kind: 'interval', every_minutes: n };
    const from = String(anchor).trim();
    if (!TIME_RE.test(from)) throw new Error('`anchor` must be HH:MM (24 h, local time).');
    if (n > MAX_ANCHORED_MINUTES) throw new Error(`\`anchor\` needs \`every_minutes\` ≤ ${MAX_ANCHORED_MINUTES}.`);
    return { kind: 'interval', every_minutes: n, anchor: from };
  }
  if (once_at != null) {
    const s = String(once_at).trim();
    const date = onceDate(s);
    if (!date) throw new Error('`once_at` must be a real date and time, YYYY-MM-DDTHH:MM (local time).');
    if (date <= now) throw new Error('`once_at` is in the past: it would never run.');
    return { kind: 'once', at: s };
  }
  const list = (Array.isArray(at) ? at : [at]).map((t) => String(t).trim());
  if (list.length === 0 || list.length > MAX_TIMES) throw new Error(`\`at\` lists 1–${MAX_TIMES} times.`);
  if (list.some((t) => !TIME_RE.test(t))) throw new Error('`at` must be HH:MM (24 h, local time).');
  const times = [...new Set(list)].sort();
  if (weekdays == null) return { kind: 'daily', times };
  const days = Array.isArray(weekdays) ? weekdays.map(Number) : [NaN];
  if (days.length === 0) throw new Error('`weekdays` is empty: list at least one day, or leave it out for every day.');
  if (days.some((d) => !Number.isInteger(d) || d < 0 || d > 6)) throw new Error('`weekdays` are 0 (Sunday) … 6 (Saturday).');
  return { kind: 'weekly', weekdays: [...new Set(days)].sort((a, b) => a - b), times };
}

/** Insert the proposal; returns its row. */
export function proposeSchedule(args = {}) {
  const projectId = requireProject();
  const name = String(args.name ?? '').trim();
  const prompt = String(args.prompt ?? '').trim();
  if (!name || name.length > 200) throw new Error('`name` is required (at most 200 characters).');
  if (!prompt || prompt.length > 20000) throw new Error('`prompt` is required (at most 20000 characters).');
  const timing = timingOf(args);
  const d = db();
  // Proposals in the Trash, or of a project in the trash, are hidden in Schedules,
  // so they do not hold a slot.
  const pending = d
    .prepare(
      'SELECT COUNT(*) AS n FROM schedules WHERE proposed = 1 AND deleted_at IS NULL AND project_id IN (SELECT id FROM projects WHERE deleted_at IS NULL)',
    )
    .get().n;
  if (pending >= MAX_PENDING_PROPOSALS) {
    throw new Error(`${pending} proposed schedules are already waiting for review; ask the user to review or delete them first.`);
  }
  const id = randomUUID();
  const now = nowRfc3339();
  d.prepare(
    `INSERT INTO schedules (id, project_id, name, prompt, engine, permission_mode, timing, enabled, proposed, proposed_by_run_id, created_at, updated_at)
     VALUES (?, ?, ?, ?, ?, 'plan', ?, 0, 1, ?, ?, ?)`,
  ).run(id, projectId, name, prompt, proposalEngine(d, projectId), JSON.stringify(timing), process.env.PUPPETEER_RUN_ID || null, now, now);
  return d.prepare('SELECT * FROM schedules WHERE id = ?').get(id);
}

export function scheduleTools() {
  return {
    schedule_propose: {
      // Every byte here goes into every session's context (test-context-budget.mjs): keep it short.
      description:
        'Propose a schedule when the user wants a prompt run on a timer. It is created OFF: nothing runs until the user approves ' +
        "it in Puppeteer > Schedules; tell them so. Each run opens a new session in this project with `prompt`, the project's " +
        'engine, read-only plan mode. Timing, exactly one of: `every_minutes` (+ `anchor`), `at` (+ `weekdays`), `once_at`. ' +
        `A past \`once_at\` or empty \`weekdays\` is refused. Runs only while the app is open; at most ${MAX_PENDING_PROPOSALS} proposals wait.`,
      inputSchema: {
        type: 'object',
        properties: {
          name: { type: 'string', description: 'Short name shown in Schedules.' },
          prompt: { type: 'string', description: 'Sent to a new session at each run.' },
          every_minutes: { type: 'integer', minimum: 1, maximum: MAX_INTERVAL_MINUTES, description: 'Run every N minutes.' },
          anchor: { type: 'string', description: `Local HH:MM the runs count from each day (fixed times). N <= ${MAX_ANCHORED_MINUTES}.` },
          at: {
            anyOf: [{ type: 'string' }, { type: 'array', items: { type: 'string' }, maxItems: MAX_TIMES }],
            description: 'Local HH:MM, one or a list: daily, or on `weekdays`.',
          },
          weekdays: { type: 'array', items: { type: 'integer', minimum: 0, maximum: 6 }, description: '0 = Sunday .. 6 = Saturday.' },
          once_at: { type: 'string', description: 'One run at local YYYY-MM-DDTHH:MM, in the future.' },
        },
        required: ['name', 'prompt'],
      },
      handler: (a) => {
        const s = proposeSchedule(a);
        return (
          `Proposed schedule "${s.name}" (id ${s.id}). It is OFF: nothing runs until the user approves it in ` +
          'Puppeteer → Schedules (one click: "Switch this on"). Tell the user that, and that schedules only run while the app is open.'
        );
      },
    },
  };
}
