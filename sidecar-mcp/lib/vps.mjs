// `vps_list` / `vps_run` of the built-in MCP server. A run only reaches the servers
// linked to its own Project (`project_servers`, env `PUPPETEER_PROJECT_ID`): a run with
// no Project sees none, and a server of another Project or in the Trash is refused
// before any ssh process starts. Never exposes secrets. Each call that reached ssh is
// logged for the server's Activity tab (lib/vps-log.mjs).

import { db, nowRfc3339 } from './store.mjs';
import { runOnServer } from './ssh.mjs';
import { recordVpsRun } from './vps-log.mjs';

// Read per call, not at import: the env is the run's scope.
const projectId = () => process.env.PUPPETEER_PROJECT_ID || null;

/** Live servers linked to the run's Project, one row per server (its roles joined). */
export function listProjectServers() {
  const pid = projectId();
  if (!pid) return [];
  // A server can be linked to one Project under several roles (PK has `role`).
  return db()
    .prepare(
      `SELECT s.id, s.label, s.host, s.port, s.username, s.auth_method, s.status, s.last_checked_at,
              group_concat(ps.role, ',') AS role
       FROM servers s JOIN project_servers ps ON ps.server_id = s.id
       WHERE ps.project_id = ? AND s.deleted_at IS NULL
       GROUP BY s.id ORDER BY s.label, s.id`,
    )
    .all(pid);
}

const isFilled = (v) => typeof v === 'string' && v.trim() !== '';

/** One live server linked to the run's Project, else undefined. */
export function getProjectServer(id) {
  const pid = projectId();
  // node:sqlite throws when binding an object or array: refuse anything but a string id.
  if (!pid || !isFilled(id)) return undefined;
  return db()
    .prepare(
      `SELECT s.id, s.label, s.host, s.port, s.username, s.auth_method, s.private_key_path
       FROM servers s
       WHERE s.id = ? AND s.deleted_at IS NULL
         AND EXISTS (SELECT 1 FROM project_servers ps WHERE ps.server_id = s.id AND ps.project_id = ?)`,
    )
    .get(id, pid);
}

export function vpsList() {
  const rows = listProjectServers();
  if (!rows.length) return 'No managed servers for this project.';
  return rows
    .map(
      (s) =>
        `- [${s.id}] ${s.label} — ${s.username}@${s.host}:${s.port} · ${s.auth_method}` +
        `${s.role ? ` · role=${s.role}` : ''}${s.status ? ` · ${s.status}` : ''}`,
    )
    .join('\n');
}

// ssh itself exits 255 (connection lost, refused, auth); any other code is the
// remote command's own result and says nothing about the server. The next test
// replaces the generic code with the precise one. `server` is the row as read before
// ssh ran: an edit meanwhile (another host, user, key) leaves the new target alone.
// True when a live server was marked.
export function noteRunExit(server, exitCode) {
  if (exitCode !== 255) return false;
  try {
    const { changes } = db()
      .prepare(
        `UPDATE servers SET status = 'offline', last_checked_at = ?, last_error_code = 'unknown',
           last_error_detail = 'ssh exited 255 during a command'
         WHERE id = ? AND deleted_at IS NULL AND host = ? AND port = ? AND username = ?
           AND auth_method = ? AND private_key_path IS ?`,
      )
      .run(nowRfc3339(), server.id, server.host, server.port, server.username, server.auth_method, server.private_key_path ?? null);
    return changes > 0;
  } catch (e) {
    // The command already ran and its result still goes back; stdout is JSON-RPC only.
    process.stderr.write(`vps_run: could not mark server ${server.id} offline: ${e.message}\n`);
    return false;
  }
}

/**
 * A refusal throws, so it comes back as a tool error (`isError`), never as a success.
 * `run` is injectable so a test can prove a refused call never spawns ssh.
 */
export function vpsRun(a, { run = runOnServer } = {}) {
  if (!projectId()) {
    throw new Error('No project for this session: vps_run only runs on servers linked to the session\'s project.');
  }
  // The handler gets the raw arguments: the input schema is not enforced before it.
  if (!isFilled(a.server_id)) throw new Error('server_id is required: pass a server id from vps_list.');
  if (!isFilled(a.command)) throw new Error('command is required: pass the shell command to run.');
  const server = getProjectServer(a.server_id);
  if (!server) throw new Error(`Server not available to this project: ${a.server_id}`);
  const started = Date.now();
  const r = run(server, a.command, {
    timeoutMs: Math.max(1000, Math.min(120000, Number(a.timeout_ms) || 30000)),
  });
  recordVpsRun({ serverId: server.id, command: a.command, result: r, durationMs: Date.now() - started });
  noteRunExit(server, r.exitCode);
  return `${r.ok ? '✓' : '✗'} ${server.label} (${server.host})\n\n${r.output}`;
}
