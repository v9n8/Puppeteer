// Skill writes from a turn nobody watches become proposals (migration 0039).
//
// A skill is read into every later session (and a change to an applied one is live at
// once through the project's symlink), so an agent nobody is watching must not change
// one by itself. A turn is unattended when its session started unattended (a schedule
// fired it, Remote Control started it: `runs.unattended`, set by the app's start_run)
// or it is a Conductor worker (`runs.role = 'worker'`). There, the five skill write
// tools park their call in `skill_proposals` and change nothing; the user approves or
// rejects it under Library › Skills. Approving runs `applySkillProposal` (through
// apply-skill-proposal.mjs), the same store call a watched turn makes, after scanning
// the content again (lib/skill-scan.mjs). Watched turns write as before.

import { randomUUID } from 'node:crypto';
import * as store from './store.mjs';
import { assertSkillArgsSafe } from './skill-scan.mjs';

export const MAX_PENDING_SKILL_PROPOSALS = 10;

/** Tool → [action, store write]. */
const WRITES = {
  skills_create: ['create', store.createSkill],
  skills_update: ['update', store.updateSkill],
  skills_delete: ['delete', (a) => store.deleteSkill(a.id)],
  skills_write_file: ['write_file', store.writeSkillFile],
  skills_delete_file: ['delete_file', store.deleteSkillFile],
};
const ACTIONS = Object.fromEntries(Object.values(WRITES).map(([action, write]) => [action, write]));

/** Whether run `runId` is a turn nobody watches. No run id or no such run: watched. */
export function isUnattended(runId) {
  const id = String(runId ?? '').trim();
  if (!id) return false;
  const run = store.db().prepare('SELECT role, unattended FROM runs WHERE id = ?').get(id);
  return Boolean(run && (run.role === 'worker' || run.unattended === 1));
}

const text = (v) => (v == null ? null : String(v));

/** Park the call of `action` with args `a` as a proposal; the message for the agent. */
export function proposeSkillChange(action, a = {}, runId = null) {
  assertSkillArgsSafe(a);
  return store.tx((d) => {
    let label;
    if (action === 'create') {
      label = String(a.name ?? '').trim();
      if (!/^[A-Za-z0-9_-]+$/.test(label)) throw new Error('skill name must only contain letters, numbers, hyphens and underscores');
      if (!String(a.description ?? '').trim()) throw new Error('description is required');
      if (d.prepare('SELECT 1 FROM skills WHERE name = ? COLLATE NOCASE').get(label)) throw new Error(`skill '${label}' already exists`);
    } else {
      const skill = a.id ? d.prepare('SELECT name FROM skills WHERE id = ?').get(String(a.id)) : null;
      if (!skill) throw new Error(`skill not found: ${a.id ?? ''}`);
      label = skill.name;
    }
    const pending = d.prepare('SELECT COUNT(*) AS n FROM skill_proposals').get().n;
    if (pending >= MAX_PENDING_SKILL_PROPOSALS) {
      throw new Error(
        `The approval queue is full: ${pending} skill changes are already waiting. Nothing was proposed; ask the user to approve or reject them in Library › Skills first.`,
      );
    }
    d.prepare(
      `INSERT INTO skill_proposals (id, action, skill_id, name, description, target, path, content, run_id, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      randomUUID(),
      action,
      action === 'create' ? null : String(a.id),
      text(a.name),
      text(a.description),
      text(a.target),
      text(a.path),
      text(a.content),
      runId || null,
      store.nowRfc3339(),
    );
    const what = a.path ? `${action} of ${label}/${a.path}` : `${action} of skill '${label}'`;
    return `Proposed: ${what}. Nobody is watching this session, so nothing changed yet: the user approves or rejects it in Library › Skills (Pending approval).`;
  });
}

/** Route the five skill write tools of `tools` (those still registered) through proposals, in place. */
export function proposeSkillWrites(tools) {
  for (const [name, [action]] of Object.entries(WRITES)) {
    const tool = tools[name];
    if (!tool) continue;
    const write = tool.handler;
    tool.handler = (a) => {
      const runId = process.env.PUPPETEER_RUN_ID || '';
      return isUnattended(runId) ? proposeSkillChange(action, a, runId) : write(a);
    };
  }
  return tools;
}

/**
 * Apply proposal `id` with the write a watched turn makes, then drop it. The content is
 * scanned again (the row may have been edited in the DB). A failed write keeps the row.
 * Returns `{ action, skill_id }` (`skill_id` of the created skill for a create).
 */
export function applySkillProposal(id) {
  const row = store.db().prepare('SELECT * FROM skill_proposals WHERE id = ?').get(String(id ?? ''));
  if (!row) throw new Error(`skill proposal not found: ${id}`);
  const write = ACTIONS[row.action];
  if (!write) throw new Error(`unknown skill proposal action: ${row.action}`);
  const args = { id: row.skill_id ?? undefined };
  for (const k of ['name', 'description', 'target', 'path', 'content']) {
    if (row[k] != null) args[k] = row[k];
  }
  assertSkillArgsSafe(args);
  const out = write(args);
  store.db().prepare('DELETE FROM skill_proposals WHERE id = ?').run(row.id);
  return { action: row.action, skill_id: row.action === 'create' ? out.id : row.skill_id };
}
