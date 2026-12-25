// Work fields of a regular note (migration 0048): deadline (due_date + optional
// due_time), priority and status. Mirrors src-tauri/src/note_work.rs so MCP and
// the app accept and refuse the same values, with the same error codes.
//
// A patch is an object with only the keys to change: absent = keep, null = clear,
// and an empty string also clears due_date / due_time / status (for clients that
// cannot send null). Secret notes never come here: they live in the Keychain vault,
// not in SQLite.

import { db, nowRfc3339, NOTE_LINKS } from './store.mjs';

export const FIELD_KEYS = ['due_date', 'due_time', 'priority', 'status'];
export const STATUSES = ['todo', 'in_progress', 'done'];
/** `notes_list` status filter: a status, or `none` = not a task (NULL). */
export const STATUS_FILTERS = [...STATUSES, 'none'];

const YMD_RE = /^\d{4}-\d{2}-\d{2}$/;
const HM_RE = /^([01]\d|2[0-3]):[0-5]\d$/;

/** A real calendar date written `YYYY-MM-DD`. */
export function validDate(s) {
  if (!YMD_RE.test(s)) return false;
  const [y, m, d] = s.split('-').map(Number);
  const date = new Date(0);
  // setUTCFullYear, not Date.UTC: the latter maps years 0–99 to 1900–1999.
  date.setUTCFullYear(y, m - 1, d);
  return date.getUTCFullYear() === y && date.getUTCMonth() === m - 1 && date.getUTCDate() === d;
}

/** A time written `HH:mm`, 00:00 to 23:59. */
export const validTime = (s) => HM_RE.test(s);

const fail = (code, hint) => {
  throw new Error(`${code}: ${hint}`);
};

function text(patch, key, current) {
  if (!(key in patch) || patch[key] === undefined) return current ?? null;
  const v = patch[key];
  if (v === null) return null;
  if (typeof v !== 'string') return fail(`invalid_${key}`, `${key} must be a string or null`);
  return v.trim() || null;
}

/** Whether `patch` names at least one work field. */
export function hasFieldPatch(patch = {}) {
  return FIELD_KEYS.some((k) => k in patch && patch[k] !== undefined);
}

/** The rules every stored value keeps; throws the first one broken. */
export function checkFields(w) {
  if (w.due_date != null && !validDate(w.due_date)) fail('invalid_due_date', 'due_date must be a real date YYYY-MM-DD');
  if (w.due_time != null) {
    if (!validTime(w.due_time)) fail('invalid_due_time', 'due_time must be HH:mm (00:00-23:59)');
    if (w.due_date == null) fail('due_time_needs_date', 'due_time needs a due_date');
  }
  if (w.priority != null && !(Number.isInteger(w.priority) && w.priority >= 1 && w.priority <= 3)) {
    fail('invalid_priority', 'priority must be 1 (high), 2 (medium), 3 (low) or null');
  }
  if (w.status != null && !STATUSES.includes(w.status)) {
    fail('invalid_status', `status must be one of ${STATUSES.join(', ')} or null`);
  }
}

/** `current` with `patch` applied, or throw (nothing is written). Clearing the date clears the time. */
export function applyFields(current = {}, patch = {}) {
  const due_date = text(patch, 'due_date', current.due_date);
  let due_time = text(patch, 'due_time', current.due_time);
  if (due_date == null && !('due_time' in patch && patch.due_time !== undefined)) due_time = null;
  const out = {
    due_date,
    due_time,
    priority: 'priority' in patch && patch.priority !== undefined ? patch.priority : (current.priority ?? null),
    status: text(patch, 'status', current.status),
  };
  checkFields(out);
  return out;
}

/** The four fields of one note, or undefined when there is no such note (or it is in the Trash). */
export function readFields(id) {
  return db().prepare('SELECT due_date, due_time, priority, status FROM notes WHERE id = ? AND deleted_at IS NULL').get(id);
}

/**
 * Write `work` (already applied and checked) to note `id`, like the app's
 * `set_note_fields`: bumps updated_at, and a changed deadline drops the reminder
 * mark so the new one is reminded too. On the right-hand side the columns still
 * hold the old row's values.
 */
export function writeFields(id, work) {
  db()
    .prepare(
      `UPDATE notes SET due_date = ?, due_time = ?, priority = ?, status = ?, updated_at = ?,
       reminded_for = CASE WHEN due_date IS ? AND due_time IS ? THEN reminded_for ELSE NULL END
       WHERE id = ?`,
    )
    .run(work.due_date, work.due_time, work.priority, work.status, nowRfc3339(), work.due_date, work.due_time, id);
}

/** `due 2026-12-10 17:30 · P1 · in_progress` — only the fields that are set; '' when none. */
export function fieldsText(n) {
  const parts = [];
  if (n.due_date) parts.push(`due ${n.due_date}${n.due_time ? ` ${n.due_time}` : ''}`);
  if (n.priority != null) parts.push(`P${n.priority}`);
  if (n.status) parts.push(n.status);
  return parts.join(' · ');
}

/**
 * Notes with their work fields, in list order. Defaults to the current project;
 * scope="all" for every project. `status` filters: a status, or `none` = not a task.
 */
export function listNotesWithFields({ scope = 'project', limit = 50, status } = {}) {
  const projectId = process.env.PUPPETEER_PROJECT_ID || null;
  const lim = Math.max(1, Math.min(200, Number(limit) || 50));
  const where = ['n.deleted_at IS NULL'];
  const params = [];
  if (scope === 'project' && projectId) {
    where.push('n.project_id = ?');
    params.push(projectId);
  }
  if (status != null && status !== '') {
    if (!STATUS_FILTERS.includes(status)) fail('invalid_status', `status filter must be one of ${STATUS_FILTERS.join(', ')}`);
    if (status === 'none') where.push('n.status IS NULL');
    else {
      where.push('n.status = ?');
      params.push(status);
    }
  }
  return db()
    .prepare(
      `SELECT n.id, n.title, n.content, n.project_id, n.updated_at,
              n.due_date, n.due_time, n.priority, n.status, ${NOTE_LINKS}
       FROM notes n WHERE ${where.join(' AND ')}
       ORDER BY n.position ASC, n.updated_at DESC LIMIT ?`,
    )
    .all(...params, lim);
}
