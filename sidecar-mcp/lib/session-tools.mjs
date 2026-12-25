// `session_flag_set`, `session_archive`: an agent tidying up flags or archives
// OTHER sessions of its own project. Only these two, both undone in one click in
// the app; no tool deletes or trashes a session.
//
// Every call is checked first (`targetRun`): the session must be in the caller's
// project (PUPPETEER_PROJECT_ID) and out of the Trash, must not be the caller
// (PUPPETEER_RUN_ID) nor the caller's conductor (archiving that takes the caller
// along), and must not be running, waiting to resume, or (to archive) have a
// running worker.
//
// The rules are kept in step BY HAND with the app's Rust (no shared code):
//   - which flags a session may take: `check_taggable` / `tag_run` in
//     src-tauri/src/commands/session_flags.rs;
//   - the archive cascade (a conductor takes its workers not archived yet under
//     one stamp; unarchiving brings back that set only): `archive_tree` /
//     `unarchive_tree` in src-tauri/src/commands/run_archive.rs.
// Change one side, change the other.
//
// No group in lib/feature-groups.mjs: History flags and the archive have no
// feature switch, so nothing hides these tools.

import { db, tx, requireProject, nowRfc3339 } from './store.mjs';

/** The run `runId` when the calling agent may change it; throws with the reason otherwise. */
export function targetRun(runId, { archive = false } = {}) {
  const projectId = requireProject();
  const id = String(runId ?? '').trim();
  if (!id) throw new Error('`run_id` is required: the run id of the session.');
  const self = process.env.PUPPETEER_RUN_ID || '';
  if (id === self) throw new Error('A session cannot change its own flag or archive itself.');
  const d = db();
  const run = d
    .prepare('SELECT id, project_id, status, interrupted_pending, conductor_run_id, deleted_at, archived_at, side_of_run_id FROM runs WHERE id = ?')
    .get(id);
  // Another project's session reads as missing: its id says nothing about it. So
  // does a side chat (TU-09): hidden from every list, never flagged or unarchived.
  if (!run || run.project_id !== projectId || run.side_of_run_id) throw new Error(`No session ${id} in this project.`);
  if (run.deleted_at) throw new Error(`Session ${id} is in the Trash.`);
  if (self) {
    const caller = d.prepare('SELECT conductor_run_id FROM runs WHERE id = ?').get(self);
    if (caller?.conductor_run_id === id) throw new Error('That is the conductor of this session; leave it to the user.');
  }
  if (run.status === 'running' || run.interrupted_pending) {
    throw new Error(`Session ${id} is running; it can be changed once it has finished.`);
  }
  if (archive) {
    const busy = d
      .prepare("SELECT COUNT(*) AS n FROM runs WHERE conductor_run_id = ?1 AND id != ?1 AND (status = 'running' OR interrupted_pending = 1)")
      .get(id).n;
    if (busy) throw new Error(`A worker of session ${id} is still running.`);
  }
  return run;
}

/**
 * The flag `key` (an id, else a name, case-insensitive) usable on a session of
 * `projectId`: a shared flag the project does not hide, or one of the project's own.
 * A flag in the Trash reads as unknown.
 */
export function findFlag(projectId, key) {
  const d = db();
  const k = String(key).trim();
  const usable = (f) => {
    if (f.project_id == null && d.prepare('SELECT 1 FROM project_hidden_flags WHERE project_id = ? AND flag_id = ?').get(projectId, f.id)) {
      throw new Error(`This project hides the flag "${f.name}".`);
    }
    return f;
  };
  // Another project's flag reads as unknown, like its sessions: its id says nothing about it.
  const byId = d.prepare('SELECT id, project_id, name FROM session_flags WHERE id = ? AND deleted_at IS NULL AND (project_id IS NULL OR project_id = ?)').get(k, projectId);
  if (byId) return usable(byId);
  const named = d
    .prepare('SELECT id, project_id, name FROM session_flags WHERE name = ? COLLATE NOCASE AND deleted_at IS NULL AND (project_id IS NULL OR project_id = ?)')
    .all(k, projectId);
  if (named.length === 1) return usable(named[0]);
  if (named.length > 1) {
    throw new Error(`"${k}" names ${named.length} flags (ids ${named.map((f) => f.id).join(', ')}); pass the id.`);
  }
  const names = d
    .prepare(
      `SELECT name FROM session_flags WHERE deleted_at IS NULL AND (project_id = ?1 OR (project_id IS NULL AND id NOT IN
         (SELECT flag_id FROM project_hidden_flags WHERE project_id = ?1))) ORDER BY project_id IS NOT NULL, position`,
    )
    .all(projectId)
    .map((f) => f.name);
  throw new Error(`No flag "${k}" in this project. Flags: ${names.join(', ') || '(none)'}.`);
}

/** Set (or clear, with an empty `flag`) the flag of session `runId`; returns the flag or null. */
export function setSessionFlag(runId, flag) {
  const run = targetRun(runId);
  const target = flag == null || String(flag).trim() === '' ? null : findFlag(run.project_id, flag);
  db().prepare('UPDATE runs SET flag_id = ? WHERE id = ?').run(target?.id ?? null, run.id);
  return target;
}

/** Archive (or bring back) session `runId` with its workers; returns the ids that moved. */
export function setSessionArchived(runId, archived) {
  const run = targetRun(runId, { archive: Boolean(archived) });
  return tx((d) => {
    if (archived) {
      if (run.archived_at) return [];
      const tree = '(id = ?1 OR conductor_run_id = ?1) AND archived_at IS NULL';
      const ids = d.prepare(`SELECT id FROM runs WHERE ${tree} ORDER BY id`).all(run.id).map((r) => r.id);
      d.prepare(`UPDATE runs SET archived_at = ?2 WHERE ${tree}`).run(run.id, nowRfc3339());
      return ids;
    }
    if (!run.archived_at) return [];
    const tree = '(id = ?1 OR (conductor_run_id = ?1 AND archived_at = ?2))';
    const ids = d.prepare(`SELECT id FROM runs WHERE ${tree} ORDER BY id`).all(run.id, run.archived_at).map((r) => r.id);
    d.prepare(`UPDATE runs SET archived_at = NULL WHERE ${tree}`).run(run.id, run.archived_at);
    return ids;
  });
}

const REFRESH = 'The Puppeteer window updates once this tool result comes back.';

export function sessionTools() {
  return {
    session_flag_set: {
      description:
        'Set the History flag ("In Review", "Done", …) of ANOTHER finished session in the current Puppeteer project, or clear it with an empty `flag`. ' +
        'Only when the user asks you to tidy up sessions. Refused for this session, a running one, or one of another project. ' +
        'It takes the session\'s run id; the user can change the flag back in History.',
      inputSchema: {
        type: 'object',
        properties: {
          run_id: { type: 'string', description: 'Run id of the session to flag.' },
          flag: { type: 'string', description: 'Flag name or id; "" removes the flag.' },
        },
        required: ['run_id', 'flag'],
      },
      handler: (a) => {
        const f = setSessionFlag(a.run_id, a.flag);
        return `${f ? `Flagged session ${a.run_id} "${f.name}".` : `Removed the flag of session ${a.run_id}.`} ${REFRESH}`;
      },
    },
    session_archive: {
      description:
        'Archive ANOTHER finished session of the current Puppeteer project (archived = true), or bring it back (false). ' +
        'Archiving hides it from History and the Board without deleting anything; a conductor takes its workers along. ' +
        'Only when the user asks you to tidy up sessions. Refused for this session, its conductor, a running one, or one of another project. ' +
        'The user can unarchive it in History › Archived.',
      inputSchema: {
        type: 'object',
        properties: {
          run_id: { type: 'string', description: 'Run id of the session.' },
          archived: { type: 'boolean', description: 'true = archive (default), false = bring back.' },
        },
        required: ['run_id'],
      },
      handler: (a) => {
        const archive = a.archived !== false;
        const ids = setSessionArchived(a.run_id, archive);
        if (!ids.length) return `Session ${a.run_id} is ${archive ? 'already archived' : 'not archived'}; nothing changed.`;
        const workers = ids.length - 1 ? ` with ${ids.length - 1} worker(s)` : '';
        return `${archive ? 'Archived' : 'Unarchived'} session ${a.run_id}${workers}. ${REFRESH}`;
      },
    },
  };
}
