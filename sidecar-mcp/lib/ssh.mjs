// Non-interactive SSH exec against a Puppeteer-managed server. Mirrors Puppeteer's own
// connection probe (BatchMode + accept-new + identity file for key auth), so it
// works for ssh-agent or passphrase-less keys and never prompts. Passphrase-
// protected keys must be loaded into ssh-agent (Puppeteer keeps passphrases in the
// Keychain, out of reach of this separate process — by design). `exitCode` lets the
// caller tell ssh's own failure (255) from a command that failed on the server.

import { execFileSync } from 'node:child_process';

export function sshArgs(server, cmd) {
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

/** `exec` is injectable so a test maps exit codes without an ssh binary. */
export function runOnServer(server, command, { timeoutMs = 30000, exec = execFileSync } = {}) {
  const cmd = String(command || '').trim();
  if (!cmd) throw new Error('command is required');

  const args = sshArgs(server, cmd);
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
