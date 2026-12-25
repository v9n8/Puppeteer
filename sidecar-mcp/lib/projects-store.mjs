// Project / repo registration for the `puppeteer` MCP server: create a project and
// link git repos to one, with the same rows the app writes (`add_project` /
// `add_repo` in src-tauri/src/commands/projects.rs) — repo coordinates are read
// off `git remote get-url origin` like `detect_project_info`.

import { randomUUID } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, realpathSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { db, tx, normIds, nowRfc3339, findProject } from './store.mjs';

// Credential stores under HOME: no project may be registered inside one, since agents and
// the file viewer read a project's files. Copy of SECRET_HOME_DIRS in
// src-tauri/src/secret_paths.rs (the test `projects_store_denies_the_same_stores` there keeps
// them equal).
const SECRET_HOME_DIRS = [
  '.puppeteer',
  '.puppeteer-dev',
  '.ssh',
  '.aws',
  '.azure',
  '.codex',
  '.gnupg',
  '.kube',
  '.docker',
  '.password-store',
  '.terraform.d',
  '.config/gh',
  '.config/glab-cli',
  '.config/gcloud',
  'Library/Keychains',
  'Library/Application Support/glab-cli',
  '.local/share/keyrings',
  '.gnome2/keyrings',
  '.local/share/kwalletd',
  'AppData/Roaming/Microsoft/Credentials',
  'AppData/Local/Microsoft/Credentials',
  'AppData/Roaming/Microsoft/Vault',
  'AppData/Local/Microsoft/Vault',
  'AppData/Roaming/Microsoft/Protect',
  'AppData/Roaming/Microsoft/Crypto',
  'AppData/Roaming/Microsoft/SystemCertificates',
  'AppData/Roaming/GitHub CLI',
  'AppData/Local/glab-cli',
  'AppData/Roaming/gcloud',
  'AppData/Roaming/gnupg',
  'AppData/Local/gnupg',
];

const inside = (child, parent) => {
  const rel = relative(parent, child);
  return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel));
};

/** An absolute, existing directory (symlinks resolved), outside credential stores. */
function normDir(path, label = 'path') {
  const raw = String(path ?? '').trim();
  if (!raw) throw new Error(`${label} is required`);
  const expanded = raw === '~' || raw.startsWith('~/') ? join(homedir(), raw.slice(1)) : raw;
  if (!isAbsolute(expanded)) throw new Error(`${label} must be absolute: ${raw}`);
  if (!existsSync(expanded)) throw new Error(`${label} does not exist: ${raw}`);
  if (!statSync(expanded).isDirectory()) throw new Error(`${label} is not a directory: ${raw}`);
  const real = realpathSync(resolve(expanded)).replace(/[\\/]+$/, '') || sep;
  const home = realpathSync(homedir());
  const secret = SECRET_HOME_DIRS.find((d) => inside(real, join(home, d)));
  if (secret) throw new Error(`${label} is inside ~/${secret} — not allowed`);
  return real;
}

/** Host + path of a remote URL: https/ssh/git schemes and scp-style `git@host:group/repo`. */
function splitRemote(raw) {
  const trimmed = String(raw).trim().replace(/\/+$/, '');
  const url = trimmed.endsWith('.git') ? trimmed.slice(0, -4) : trimmed;
  if (!url.includes('://')) {
    const i = url.indexOf(':');
    if (i >= 0) {
      const userhost = url.slice(0, i);
      return { host: userhost.split('@').pop().toLowerCase(), path: url.slice(i + 1) };
    }
  }
  const noScheme = url.includes('://') ? url.slice(url.indexOf('://') + 3) : url;
  const slash = noScheme.indexOf('/');
  if (slash < 0) return null;
  return { host: noScheme.slice(0, slash).split('@').pop().toLowerCase(), path: noScheme.slice(slash + 1) };
}

/** Provider coordinates of a remote URL (`parse_remote_url` in projects.rs), or null. */
export function parseRemoteUrl(raw) {
  const split = splitRemote(raw);
  if (!split) return null;
  const segments = split.path.split(/[?#]/)[0].split('/').filter(Boolean);
  if (segments.length < 2) return null;
  if (split.host.includes('gitlab')) {
    return { provider: 'gitlab', github_owner: null, github_repo: null, gitlab_project_path: segments.join('/') };
  }
  if (split.host.includes('github')) {
    return { provider: 'github', github_owner: segments[0], github_repo: segments.at(-1), gitlab_project_path: null };
  }
  return null;
}

// Inside a run this server inherits the run's GIT_CONFIG_* entries, whose proxy
// `insteadOf` rewrites https://github.com/… to a local URL with no coordinates.
// Like the hook chain (sidecar-proxy/git-hooks/puppeteer-chain.sh), keep only the
// entries the app itself was started with: they are numbered below the base.
function originEnv() {
  const base = process.env.PUPPETEER_GIT_CONFIG_BASE;
  return base && /^\d+$/.test(base) ? { ...process.env, GIT_CONFIG_COUNT: base } : process.env;
}

function originUrl(dir) {
  try {
    return execFileSync('git', ['remote', 'get-url', 'origin'], {
      cwd: dir,
      env: originEnv(),
      encoding: 'utf8',
      timeout: 5000,
      stdio: ['ignore', 'pipe', 'ignore'],
      windowsHide: true,
    }).trim();
  } catch {
    return null;
  }
}

const isGitRepo = (dir) => existsSync(join(dir, '.git'));

/** Repo row fields for `dir`: name + provider coordinates (explicit remote_url wins over origin). */
function repoFields(dir, { name, remote_url } = {}) {
  const url = remote_url != null && String(remote_url).trim() ? String(remote_url).trim() : originUrl(dir);
  const remote = url ? parseRemoteUrl(url) : null;
  if (remote_url != null && String(remote_url).trim() && !remote) {
    throw new Error(`remote_url is not a GitHub/GitLab repo URL: ${remote_url}`);
  }
  return {
    name: String(name ?? '').trim() || basename(dir),
    path: dir,
    provider: remote?.provider ?? 'github',
    github_owner: remote?.github_owner ?? null,
    github_repo: remote?.github_repo ?? null,
    gitlab_project_path: remote?.gitlab_project_path ?? null,
  };
}

/** The project root itself and its immediate subdirectories that are git repos (`detect_project_info`). */
function detectRepos(root) {
  const found = isGitRepo(root) ? [root] : [];
  let entries = [];
  try {
    entries = readdirSync(root, { withFileTypes: true });
  } catch {
    /* unreadable root: just the root itself */
  }
  const subdirs = entries
    .filter((e) => e.isDirectory())
    .map((e) => join(root, e.name))
    .sort();
  return found.concat(subdirs.filter(isGitRepo));
}

function reviveRepo(d, id, f) {
  d.prepare(
    `UPDATE repos SET deleted_at = NULL, name = ?, github_owner = ?, github_repo = ?, provider = ?, gitlab_project_path = ?, gitlab_project_id = NULL
     WHERE id = ?`,
  ).run(f.name, f.github_owner, f.github_repo, f.provider, f.gitlab_project_path, id);
  return { id, ...f };
}

function insertRepo(d, projectId, f, now) {
  const id = randomUUID();
  d.prepare(
    `INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at, provider, gitlab_project_path, gitlab_project_id)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)`,
  ).run(id, projectId, f.name, f.path, f.github_owner, f.github_repo, now, f.provider, f.gitlab_project_path);
  return { id, ...f };
}

/**
 * Register a folder as a Puppeteer project (appended to the manual order). With
 * `detect_repos` (default) the root and its immediate git subfolders are linked
 * as repos, like the app's "Add project" dialog. A folder whose project is in
 * the Trash brings that project back as it was (same id, sessions and repos;
 * `name` / `detect_repos` are not applied), like `add_project`; the result then
 * has `restored: true`.
 */
export function createProject({ path, name, detect_repos = true } = {}) {
  const dir = normDir(path);
  const projectName = String(name ?? '').trim() || basename(dir) || 'Project';
  const d = db();
  const dup = d.prepare('SELECT id, name, deleted_at FROM projects WHERE path = ?').get(dir);
  if (dup?.deleted_at) {
    return tx((t) => {
      t.prepare('UPDATE projects SET deleted_at = NULL WHERE id = ?').run(dup.id);
      const repos = t
        .prepare(
          'SELECT id, name, path, provider, github_owner, github_repo, gitlab_project_path FROM repos WHERE project_id = ? AND deleted_at IS NULL ORDER BY name',
        )
        .all(dup.id);
      return { id: dup.id, name: dup.name, path: dir, repos, restored: true };
    });
  }
  if (dup) throw new Error(`"${dir}" is already the project "${dup.name}" (${dup.id})`);
  const repos = detect_repos === false ? [] : detectRepos(dir).map((r) => repoFields(r));
  const now = nowRfc3339();
  return tx((t) => {
    const id = randomUUID();
    const { next } = t.prepare('SELECT COALESCE(MAX(position), -1) + 1 AS next FROM projects').get();
    t.prepare('INSERT INTO projects (id, name, path, created_at, position) VALUES (?, ?, ?, ?, ?)').run(
      id,
      projectName,
      dir,
      now,
      next,
    );
    return { id, name: projectName, path: dir, repos: repos.map((f) => insertRepo(t, id, f, now)) };
  });
}

/**
 * Link a git repo folder to a project (`project` id or name, else the current
 * one). Provider coordinates come from `remote_url` or the repo's origin. The
 * folder's repo in the Trash comes back (same id, runs still linked) with these
 * fields instead of a twin, like `add_repo`.
 */
export function addRepo({ path, project, name, remote_url } = {}) {
  const dir = normDir(path);
  const target =
    project != null && String(project).trim()
      ? findProject(project)
      : (() => {
          const id = process.env.PUPPETEER_PROJECT_ID || null;
          if (!id) throw new Error('no current project — pass project="<id or name>" (see projects_list)');
          return findProject(id);
        })();
  const d = db();
  const dup = d
    .prepare('SELECT id, deleted_at FROM repos WHERE project_id = ? AND path = ? ORDER BY deleted_at IS NOT NULL, deleted_at DESC')
    .get(target.id, dir);
  if (dup && !dup.deleted_at) throw new Error(`"${dir}" is already linked to project "${target.name}" (repo ${dup.id})`);
  const fields = repoFields(dir, { name, remote_url });
  const repo = tx((t) => (dup ? reviveRepo(t, dup.id, fields) : insertRepo(t, target.id, fields, nowRfc3339())));
  return { project: target, repo, git: isGitRepo(dir) };
}

/**
 * Move repos (`id` or `ids`) to the Trash (`remove_repo`), all or nothing. The
 * row, the folder on disk and the runs' link stay until a purge from the Trash.
 */
export function removeRepos({ ids } = {}) {
  const list = normIds(ids);
  return tx((d) => {
    const get = d.prepare(
      'SELECT r.id, r.name, r.path, p.name AS project_name FROM repos r JOIN projects p ON p.id = r.project_id WHERE r.id = ? AND r.deleted_at IS NULL',
    );
    const rows = list.map((id) => get.get(id));
    const missing = list.filter((_, i) => !rows[i]);
    if (missing.length) throw new Error(`repo not found: ${missing.join(', ')} (see repos_list)`);
    const stamp = d.prepare('UPDATE repos SET deleted_at = ? WHERE id = ?');
    const now = nowRfc3339();
    for (const id of list) stamp.run(now, id);
    return rows;
  });
}
