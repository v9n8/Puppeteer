// Project-context helpers for the current run's working directory
// (PUPPETEER_PROJECT_PATH): a bounded file tree and read-only git introspection.
// Git calls shell out to the `git` binary with a hard timeout and never mutate.

import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const SKIP_DIRS = new Set([
  'node_modules', '.git', 'target', 'dist', 'build', '.next', '.nuxt',
  '.svelte-kit', 'vendor', '.venv', 'venv', '__pycache__', '.cache',
  '.puppeteer', '.idea', '.vscode', 'coverage', '.turbo', 'out',
]);

function projectRoot() {
  const p = process.env.PUPPETEER_PROJECT_PATH;
  if (!p) throw new Error('PUPPETEER_PROJECT_PATH is not set — no current project');
  return p;
}

/**
 * Render a bounded directory tree rooted at the project (or a subdir).
 * Caps total entries and depth so huge repos don't blow up the context.
 */
export function fileTree({ subpath = '', maxDepth = 3, maxEntries = 400 } = {}) {
  const root = projectRoot();
  const start = path.resolve(root, subpath || '.');
  if (!fs.existsSync(start)) throw new Error(`path not found: ${subpath || '.'}`);
  // Real paths, compared with a separator: a symlink out of the project, or a
  // sibling sharing its name as a prefix (`proj-secrets` vs `proj`), must not pass.
  const r = fs.realpathSync(root);
  const t = fs.realpathSync(start);
  if (t !== r && !t.startsWith(r.endsWith(path.sep) ? r : r + path.sep)) {
    throw new Error('subpath escapes the project directory');
  }

  const lines = [];
  let count = 0;
  let truncated = false;

  const walk = (dir, depth, prefix) => {
    if (depth > maxDepth || truncated) return;
    let entries;
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    entries = entries
      .filter((e) => !e.name.startsWith('.') || e.name === '.env.example')
      .filter((e) => !(e.isDirectory() && SKIP_DIRS.has(e.name)))
      .sort((a, b) => (a.isDirectory() === b.isDirectory() ? a.name.localeCompare(b.name) : a.isDirectory() ? -1 : 1));
    for (const e of entries) {
      if (count >= maxEntries) {
        truncated = true;
        return;
      }
      count += 1;
      lines.push(`${prefix}${e.isDirectory() ? '📁 ' : ''}${e.name}`);
      if (e.isDirectory()) walk(path.join(dir, e.name), depth + 1, `${prefix}  `);
    }
  };

  walk(start, 1, '');
  const header = path.relative(root, start) || path.basename(root);
  let out = `${header}/\n${lines.join('\n')}`;
  if (truncated) out += `\n… [truncated at ${maxEntries} entries — narrow with subpath or lower maxDepth]`;
  return out;
}

// These tools run unasked, outside Codex's sandbox: a repo's own config must
// not run a program here (core.fsmonitor is a command, as in code-index.mjs).
function git(args) {
  const cwd = projectRoot();
  try {
    return execFileSync('git', ['-c', 'core.fsmonitor=false', ...filterOverrides(cwd), ...args], {
      cwd,
      encoding: 'utf8',
      timeout: 10000,
      maxBuffer: 4 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    }).trim();
  } catch (e) {
    const msg = (e && (e.stderr || e.message)) || String(e);
    throw new Error(`git ${args[0]} failed: ${String(msg).split('\n')[0]}`);
  }
}

// A clean / process filter (`filter.<name>.*`, picked by `.gitattributes`) is a
// command too, so each driver the repo's config defines is blanked. Only the
// user's own (system, global, `-c`) ones stay, e.g. git-lfs. Reading config
// runs nothing. The name is the repo's data: `-c` splits at the first `=`, so
// a name holding one could not be blanked and the call is refused.
function filterOverrides(cwd) {
  let listed;
  try {
    listed = execFileSync('git', ['config', '--show-scope', '--null', '--name-only', '--get-regexp', '^filter\\..*\\.(clean|smudge|process)$'], {
      cwd,
      encoding: 'utf8',
      timeout: 10000,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    });
  } catch (e) {
    if (e && e.status === 1) return []; // no filter configured
    throw e;
  }
  const parts = listed.split('\0');
  const names = new Set();
  for (let i = 0; i + 1 < parts.length; i += 2) {
    if (['system', 'global', 'command'].includes(parts[i])) continue;
    names.add(parts[i + 1].replace(/^filter\./, '').replace(/\.[^.]+$/, ''));
  }
  return [...names].flatMap((name) => {
    if (name.includes('=')) throw new Error(`the repo configures a filter named ${JSON.stringify(name)}, which cannot be turned off`);
    // A required filter that did not run would fail the command.
    return ['clean=', 'process=', 'smudge=', 'required=false'].flatMap((kv) => ['-c', `filter.${name}.${kv}`]);
  });
}

export function gitStatus() {
  const branch = git(['rev-parse', '--abbrev-ref', 'HEAD']);
  // Checking a submodule's work tree runs git in it, under its own config and
  // filters, which the overrides above do not reach. Its new commits still show.
  const status = git(['status', '--short', '--branch', '--ignore-submodules=dirty']);
  // `log.showSignature` would run `gpg.program`.
  const lastCommits = git(['log', '-5', '--oneline', '--no-decorate', '--no-show-signature']);
  return `Branch: ${branch}\n\n## git status\n${status || '(clean)'}\n\n## recent commits\n${lastCommits || '(none)'}`;
}

export function gitDiff({ staged = false, stat = false, maxChars = 12000 } = {}) {
  // An external diff driver and a textconv filter are commands too; submodules
  // as in gitStatus.
  const args = ['diff', '--no-ext-diff', '--no-textconv', '--ignore-submodules=dirty'];
  if (staged) args.push('--cached');
  if (stat) args.push('--stat');
  let out = git(args);
  if (!out) return staged ? '(no staged changes)' : '(no unstaged changes)';
  if (out.length > maxChars) out = `${out.slice(0, maxChars)}\n… [diff truncated, ${out.length - maxChars} more chars — use stat=true for an overview]`;
  return out;
}
