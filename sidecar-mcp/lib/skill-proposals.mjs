// Skill and rule writes from a turn nobody watches become proposals (migrations 0039,
// 0042).
//
// A skill or a rule is read into every later session (and a change to an applied one is
// live at once through the project's symlink), so an agent nobody is watching must not
// change one by itself. A turn is unattended when its session started unattended (a
// schedule fired it, Remote Control started it: `runs.unattended`, set by the app's
// start_run) or it is a Conductor worker (`runs.role = 'worker'`). There, the five skill
// and three rule write tools park their call in `skill_proposals` (one queue; `kind` says
// skill or rule) and change nothing; the user approves or rejects it under Library ›
// Skills or Library › Rules. Approving runs `applySkillProposal` (through
// apply-skill-proposal.mjs), the same store call a watched turn makes, after scanning
// the content again (lib/skill-scan.mjs). Watched turns write as before.

import { randomUUID } from 'node:crypto';
import * as store from './store.mjs';
import { assertSkillArgsSafe } from './skill-scan.mjs';

export const MAX_PENDING_SKILL_PROPOSALS = 10;

/** Tool → [kind, action, store write]. */
const WRITES = {
  skills_create: ['skill', 'create', store.createSkill],
  skills_update: ['skill', 'update', store.updateSkill],
  skills_delete: ['skill', 'delete', (a) => store.deleteSkill(a.id)],
  skills_write_file: ['skill', 'write_file', store.writeSkillFile],
  skills_delete_file: ['skill', 'delete_file', store.deleteSkillFile],
  rules_create: ['rule', 'create', store.createRule],
  rules_update: ['rule', 'update', store.updateRule],
  rules_delete: ['rule', 'delete', (a) => store.deleteRule(a.id)],
};
/** `${kind}:${action}` → store write. */
const ACTIONS = Object.fromEntries(Object.values(WRITES).map(([kind, action, write]) => [`${kind}:${action}`, write]));
/** The library table of each kind, and where the user decides. */
const TABLE = { skill: 'skills', rule: 'rules' };
const PLACE = { skill: 'Library › Skills', rule: 'Library › Rules' };

/** Whether run `runId` is a turn nobody watches. No run id or no such run: watched. */
export function isUnattended(runId) {
  const id = String(runId ?? '').trim();
  if (!id) return false;
  const run = store.db().prepare('SELECT role, unattended FROM runs WHERE id = ?').get(id);
  return Boolean(run && (run.role === 'worker' || run.unattended === 1));
}

const text = (v) => (v == null ? null : String(v));

/**
 * Park the call of `action` on a `kind` (skill | rule) with args `a` as a proposal; the
 * message for the agent. The cap counts skill and rule proposals together.
 */
export function proposeSkillChange(action, a = {}, runId = null, kind = 'skill') {
  assertSkillArgsSafe(a, kind);
  const table = TABLE[kind];
  if (!table) throw new Error(`unknown proposal kind: ${kind}`);
  return store.tx((d) => {
    let label;
    if (action === 'create') {
      label = String(a.name ?? '').trim();
      if (!/^[A-Za-z0-9_-]+$/.test(label)) throw new Error(`${kind} name must only contain letters, numbers, hyphens and underscores`);
      if (!String(a.description ?? '').trim()) throw new Error('description is required');
      if (d.prepare(`SELECT 1 FROM ${table} WHERE name = ? COLLATE NOCASE`).get(label)) throw new Error(`${kind} '${label}' already exists`);
    } else {
      const item = a.id ? d.prepare(`SELECT name FROM ${table} WHERE id = ?`).get(String(a.id)) : null;
      if (!item) throw new Error(`${kind} not found: ${a.id ?? ''}`);
      label = item.name;
    }
    const pending = d.prepare('SELECT COUNT(*) AS n FROM skill_proposals').get().n;
    if (pending >= MAX_PENDING_SKILL_PROPOSALS) {
      throw new Error(
        `The approval queue is full: ${pending} skill and rule changes are already waiting. Nothing was proposed; ask the user to approve or reject them in Library › Skills or Library › Rules first.`,
      );
    }
    // Only a skill has files besides its main one; a rule's stray `path` is dropped.
    const path = kind === 'skill' ? text(a.path) : null;
    d.prepare(
      `INSERT INTO skill_proposals (id, kind, action, skill_id, name, description, target, path, content, run_id, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      randomUUID(),
      kind,
      action,
      action === 'create' ? null : String(a.id),
      text(a.name),
      text(a.description),
      text(a.target),
      path,
      text(a.content),
      runId || null,
      store.nowRfc3339(),
    );
    const what = path ? `${action} of ${label}/${path}` : `${action} of ${kind} '${label}'`;
    return `Proposed: ${what}. Nobody is watching this session, so nothing changed yet: the user approves or rejects it in ${PLACE[kind]} (Pending approval).`;
  });
}

/** Route the skill and rule write tools of `tools` (those still registered) through proposals, in place. */
export function proposeSkillWrites(tools) {
  for (const [name, [kind, action]] of Object.entries(WRITES)) {
    const tool = tools[name];
    if (!tool) continue;
    const write = tool.handler;
    tool.handler = (a) => {
      const runId = process.env.PUPPETEER_RUN_ID || '';
      return isUnattended(runId) ? proposeSkillChange(action, a, runId, kind) : write(a);
    };
  }
  return tools;
}

/**
 * Apply proposal `id` with the write a watched turn makes, then drop it. The content is
 * scanned again (the row may have been edited in the DB). A failed write keeps the row.
 * Returns `{ kind, action, skill_id }` (`skill_id`: the skill or rule; the created one's
 * for a create).
 */
export function applySkillProposal(id) {
  const row = store.db().prepare('SELECT * FROM skill_proposals WHERE id = ?').get(String(id ?? ''));
  if (!row) throw new Error(`proposal not found: ${id}`);
  const write = ACTIONS[`${row.kind}:${row.action}`];
  if (!write) throw new Error(`unknown ${row.kind} proposal action: ${row.action}`);
  const args = { id: row.skill_id ?? undefined };
  for (const k of ['name', 'description', 'target', 'path', 'content']) {
    if (row[k] != null) args[k] = row[k];
  }
  assertSkillArgsSafe(args, row.kind);
  const out = write(args);
  store.db().prepare('DELETE FROM skill_proposals WHERE id = ?').run(row.id);
  return { kind: row.kind, action: row.action, skill_id: row.action === 'create' ? out.id : row.skill_id };
}
