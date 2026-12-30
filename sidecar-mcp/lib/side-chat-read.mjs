// `session_read` on a side chat (SE-40): the calling session may read its own
// side chats, and only their own turns. The session composer references a side
// chat by run id; every other tool (`store.getRun`, the lists, `targetRun`)
// still hides side chats.
//
// The caller is `PUPPETEER_RUN_ID`, which the app sets per run for Claude and
// Codex alike; the `run_id` argument is only a bound SQL parameter. A side chat
// of another session, another project or the Trash is not found here, so it
// reads the same as an unknown id.
//
// A side chat's log starts with the history copied from its main session; its
// own turns start at byte `runs.side_from`. The read starts there and has no
// other source: the row carries no `transcript_path`, so the main session's
// transcript can never be served in its place.

import fs from 'node:fs';
import { db, requireProject } from './store.mjs';
import { parseTranscript, runLogPath } from './transcript.mjs';

/**
 * Side chat `runId` of the calling session, in the current project and not
 * trashed; else null. `main_title`: its main session's title (`sideChatHeading`).
 */
export function ownSideChat(runId, env = process.env) {
  const caller = String(env.PUPPETEER_RUN_ID || '');
  if (!caller || typeof runId !== 'string' || !runId) return null;
  const row = db()
    .prepare(
      `SELECT r.id, r.title, r.type, r.engine, r.status, r.side_from, r.created_at,
              p.name AS project_name, p.path AS project_path, m.title AS main_title
       FROM runs r JOIN projects p ON p.id = r.project_id
       LEFT JOIN runs m ON m.id = r.side_of_run_id
       WHERE r.id = ? AND r.side_of_run_id = ? AND r.project_id = ?
         AND r.deleted_at IS NULL AND p.deleted_at IS NULL`,
    )
    .get(runId, caller, requireProject());
  return row ? { ...row, sideChat: true } : null;
}

/**
 * The bytes of `file` from the first line that starts at or after `from`, or
 * null when nothing is there. Cut as bytes, not as a decoded string: `from` is
 * a byte offset, and the copied history may hold multibyte text.
 */
export function readLogFrom(file, from) {
  const start = Math.max(0, Math.floor(Number(from) || 0));
  const fd = fs.openSync(file, 'r');
  try {
    const size = fs.fstatSync(fd).size;
    // One byte back tells whether `start` is a line start.
    const at = Math.max(0, start - 1);
    if (start >= size) return null;
    const buf = Buffer.alloc(size - at);
    let got = 0;
    while (got < buf.length) {
      const n = fs.readSync(fd, buf, got, buf.length - got, at + got);
      if (n === 0) break;
      got += n;
    }
    const bytes = buf.subarray(0, got);
    let begin = 0;
    if (start > 0 && bytes[0] !== 0x0a) {
      const nl = bytes.indexOf(0x0a);
      if (nl < 0) return null;
      begin = nl + 1;
    } else if (start > 0) {
      begin = 1;
    }
    return begin < bytes.length ? bytes.subarray(begin) : null;
  } finally {
    fs.closeSync(fd);
  }
}

/** Its own turns (`{messages, source}`, as `readRunTranscript`); null when the log is missing, unreadable or has none. */
export function readSideChatTranscript(run, projectPath, env = process.env) {
  const file = runLogPath(run, projectPath, env);
  if (!file) return null;
  try {
    const bytes = readLogFrom(file, run.side_from);
    if (!bytes) return null;
    const messages = parseTranscript(bytes.toString('utf8'));
    return messages.length ? { messages, source: file } : null;
  } catch {
    // Missing or unreadable log: there is no other source to try.
    return null;
  }
}
