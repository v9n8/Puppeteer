// Non-interactive SSH exec against a Puppeteer-managed server; BatchMode, so it never
// prompts. In a run that wrote a per-run ssh config (`PUPPETEER_SSH_CONFIG`, written by
// `build_ssh_config` in src-tauri/src/runs/ssh_access.rs) that has this server, ssh gets
// `-F <config> -- <alias>`: the same Host block, key and agent as the run's own `ssh <alias>`.
// `-F` is passed here, not left to the sidecar-proxy shim: Node does not run the Windows
// `ssh.cmd` shim, so there only an explicit `-F` reaches ssh.exe. No config, a server not in
// it, or any doubt about the file → today's `user@host` argv and the user's own ssh config.
// Codex does not hand `PUPPETEER_SSH_CONFIG` to this MCP server, so a Codex run always takes
// that path. `exitCode` lets the caller tell ssh's own failure (255) from a command that
// failed on the server.

import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';

// The alias goes into argv after `--`; anything else (an option-looking word, a pattern
// list) in a file named by an env variable means the file is not ours.
const SAFE_ALIAS = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const MATCH_KEYS = ['hostname', 'user', 'port'];

/** An `IdentityFile` value as `build_ssh_config` writes it (its `ssh_config_value`). */
const configValue = (v) => (/\s/.test(v) ? `"${v}"` : v);

/**
 * The alias of the one `Host` block of the run's config that points at this server, else
 * null. Points at = `HostName`, `User`, `Port` equal, and the same key: a key server with a
 * stored path has exactly that one `IdentityFile`, any other server none (a key edited
 * after the run started would otherwise run with the run's stale key). Strict on purpose:
 * the file is parsed in the shape `build_ssh_config` (src-tauri/src/runs/ssh_access.rs)
 * writes it, so a format change there must change this parser too. What it never writes
 * (`Match`, `Include`, a keyword that is not plain letters as in `Key=value`, an option
 * before the first `Host`, a `Host` that is not one plain alias or repeats one, a repeated
 * or multi-word match value) makes the block or the file not match, so ssh keeps today's
 * argv instead of reaching a wrong host.
 */
export function runConfigAlias(server, text) {
  const want = { hostname: String(server.host), user: String(server.username), port: String(server.port || 22) };
  const keyPath = server.auth_method === 'key' && server.private_key_path ? configValue(server.private_key_path) : null;
  const blocks = [];
  let block = null;
  for (const raw of String(text).split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('#')) continue;
    const [key, ...rest] = line.split(/\s+/);
    // ssh also reads `Key=value` and `Key =value`; the writer never does.
    if (!/^[A-Za-z]+$/.test(key) || rest[0]?.startsWith('=')) return null;
    const name = key.toLowerCase();
    if (name === 'host') {
      // ssh applies every block whose pattern matches, first value wins: a pattern or a
      // repeated alias could lend another block's HostName to ours, so the file is not ours.
      const alias = rest.join(' ');
      if (!SAFE_ALIAS.test(alias) || blocks.some((b) => b.alias === alias)) return null;
      block = { alias, seen: {}, identityFiles: [], bad: false };
      blocks.push(block);
      continue;
    }
    if (!block || name === 'match' || name === 'include') return null;
    if (name === 'identityfile') {
      block.identityFiles.push(line.slice(key.length).trim());
      continue;
    }
    if (!MATCH_KEYS.includes(name)) continue;
    if (rest.length !== 1 || name in block.seen) block.bad = true;
    block.seen[name] = rest.join(' ');
  }
  const sameKey = (b) => (keyPath ? b.identityFiles.length === 1 && b.identityFiles[0] === keyPath : !b.identityFiles.length);
  const hits = blocks.filter((b) => !b.bad && MATCH_KEYS.every((k) => b.seen[k] === want[k]) && sameKey(b));
  return hits.length === 1 ? hits[0].alias : null;
}

/** `{ path, alias }` when the run's config has this server, else null. */
function runConfigFor(server, path) {
  let text;
  try {
    text = readFileSync(path, 'utf8');
  } catch (e) {
    // Falls back like a run without a config; the line says why the alias was not used.
    process.stderr.write(`vps_run: could not read the run's ssh config, using user@host: ${e?.code || e?.message}\n`);
    return null;
  }
  const alias = runConfigAlias(server, text);
  return alias ? { path, alias } : null;
}

/** `run` = `{ path, alias }` of the run's config Host block; the block carries user, port and key. */
export function sshArgs(server, cmd, run = null) {
  if (run) {
    return [
      '-F', run.path,
      '-o', 'BatchMode=yes',
      '-o', 'ConnectTimeout=10',
      '-o', 'StrictHostKeyChecking=accept-new',
      '--', run.alias, cmd,
    ];
  }
  const args = [
    '-o', 'BatchMode=yes',
    '-o', 'ConnectTimeout=10',
    '-o', 'StrictHostKeyChecking=accept-new',
    '-p', String(server.port || 22),
  ];
  if (server.auth_method === 'key' && server.private_key_path) {
    args.push('-i', server.private_key_path);
  }
  // `--` ends ssh's options: a username like `-oProxyCommand=…` stays a username.
  args.push('--', `${server.username}@${server.host}`, cmd);
  return args;
}

/**
 * What a failed execFileSync of ssh means for the caller: the text the agent gets (unchanged),
 * plus the exit status for the command log. A timeout, a signal or an ssh that could not start
 * has no status.
 */
export function sshFailure(e, timeoutMs) {
  if (e && e.code === 'ETIMEDOUT') {
    return { ok: false, output: `Timed out after ${timeoutMs / 1000}s`, exitCode: null, timedOut: true };
  }
  // execFileSync attaches stdout/stderr of the failed command.
  const stdout = e && e.stdout ? String(e.stdout) : '';
  const stderr = e && e.stderr ? String(e.stderr) : '';
  const tail = `${stdout}${stderr}`.trim() || (e && e.message) || 'ssh failed';
  return { ok: false, output: tail, exitCode: Number.isInteger(e?.status) ? e.status : null, timedOut: false };
}

/**
 * `exec` is injectable so a test maps exit codes without an ssh binary; `sshConfig` so a
 * test names its own config file instead of the run's.
 */
export function runOnServer(
  server,
  command,
  { timeoutMs = 30000, exec = execFileSync, sshConfig = process.env.PUPPETEER_SSH_CONFIG } = {},
) {
  const cmd = String(command || '').trim();
  if (!cmd) throw new Error('command is required');

  const args = sshArgs(server, cmd, sshConfig ? runConfigFor(server, sshConfig) : null);
  try {
    const out = exec('ssh', args, {
      encoding: 'utf8',
      timeout: timeoutMs,
      maxBuffer: 4 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    });
    return { ok: true, output: out.trim() || '(no output)', exitCode: 0, timedOut: false };
  } catch (e) {
    return sshFailure(e, timeoutMs);
  }
}
