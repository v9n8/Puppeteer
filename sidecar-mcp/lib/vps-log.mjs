// The per-server log of `vps_run` (table `server_commands`, read by the app's Activity tab of a
// server, src-tauri/src/commands/vps_server_commands.rs). One row per call that reached ssh, kept
// 30 days. The command and the output come from the agent and the server, so both are redacted
// before they are cut and stored.

import { randomUUID } from 'node:crypto';
import { db } from './store.mjs';
import { redactLog } from './dev-servers.mjs';

export const COMMAND_MAX = 4096;
export const OUTPUT_TAIL_MAX = 2048;
export const KEEP_DAYS = 30;
const DAY_MS = 86_400_000;
// Bounds the regex work on a 4 MiB output; the stored text is far smaller.
const REDACT_WINDOW = 16_384;
const REDACTED = '[redacted]';

// redactLog has no rule for password flags, and it also feeds the dev-server logs, so these
// stay here. Only the flags that always take a secret: `-p` is a password for mysql / mariadb
// (attached only: `mysql -p shop` asks for one) and sshpass, and means something else for
// `mkdir -p`, `ssh -p 22` or `cp -pr`. The program word may sit anywhere (`docker exec -it db
// mysql`, `ssh h "mysql …"`), but `-p` counts only among its own options: the rule crosses
// option tokens, each with at most one value, so `docker exec mysql mkdir -pv` is kept.
// Every token's role is fixed by its first character (an option starts with `-`, a value never
// does), and a value is never the program word itself (else each later `mysql` of a crafted
// `mysql -x mysql -x …` line would rescan the rest), so a 16 KB output line costs linear time.
const VALUE = String.raw`("[^"]*"|'[^']*'|[^\s"';&|)]+)`;
const PROGRAM_START = String.raw`(?:^|[\s;&|("'])`;
const MYSQL_WORD = String.raw`(?:[^\s;&|"'(]*/)?(?:mysqldump|mariadb-dump|mysql|mariadb)(?=\s)`;
const SSHPASS_WORD = String.raw`(?:[^\s;&|"'(]*/)?sshpass(?=\s)`;
const OPTION_VALUE = String.raw`(?:"[^"]*"|'[^']*'|(?!${MYSQL_WORD})[^-\s;&|"'][^\s;&|]*)`;
const MYSQL_OPTIONS = String.raw`(?:\s+-(?!p)[^\s;&|]*(?:\s+${OPTION_VALUE})?)*?`;
// sshpass options before the wrapped command: -f / -d / -P take a value, -e / -v / -h / -V none.
const SSHPASS_OPTIONS = String.raw`(?:\s+(?:-[fdP](?:[^\s;&|]+|\s+(?!${SSHPASS_WORD})[^\s;&|]+)|-[evhV]+))*`;
const PASSWORD_FLAG_RULES = [
  new RegExp(String.raw`(--(?:password|passwd|passphrase|pass|token|secret|api-?key)(?:=|\s+))${VALUE}`, 'gi'),
  new RegExp(String.raw`(${PROGRAM_START}${MYSQL_WORD}${MYSQL_OPTIONS}\s-p)${VALUE}`, 'g'),
  new RegExp(String.raw`(${PROGRAM_START}${SSHPASS_WORD}${SSHPASS_OPTIONS}\s+-p\s*)${VALUE}`, 'g'),
];

// A `$VAR` reference is kept, like redactLog does; a quoted value keeps its quotes.
const maskValue = (value) => {
  if (value.startsWith('$')) return value;
  const q = value[0] === '"' || value[0] === "'" ? value[0] : '';
  return `${q}${REDACTED}${q}`;
};

/** redactLog plus the password flags of a shell command. */
export function redactCommandText(text) {
  let out = redactLog(String(text ?? ''));
  for (const re of PASSWORD_FLAG_RULES) out = out.replace(re, (_, flag, value) => `${flag}${maskValue(value)}`);
  return out;
}

const isHigh = (code) => code >= 0xd800 && code <= 0xdbff;
const isLow = (code) => code >= 0xdc00 && code <= 0xdfff;

// Cuts in UTF-16 units, never between the two halves of a character (an emoji): a lone
// surrogate is not valid text.
function head(s, max) {
  if (s.length <= max) return s;
  return s.slice(0, isHigh(s.charCodeAt(max - 1)) ? max - 1 : max);
}
function tail(s, max) {
  if (s.length <= max) return s;
  const start = s.length - max;
  return s.slice(isLow(s.charCodeAt(start)) ? start + 1 : start);
}

/** The first 4096 units of the redacted command. Redacted before the cut, so a secret on the
 *  edge is never half kept; a word the window cut in two is dropped for the same reason. */
export function storedCommand(command) {
  const s = String(command ?? '');
  let window = head(s, REDACT_WINDOW);
  if (window.length < s.length) window = window.replace(/(?<=\s)\S{1,512}$/, '');
  return head(redactCommandText(window), COMMAND_MAX).toWellFormed();
}

/** The last 2048 units of the redacted output, or null when there is none. */
export function storedOutput(output) {
  const s = String(output ?? '');
  if (!s) return null;
  let window = tail(s, REDACT_WINDOW);
  if (window.length < s.length) window = window.replace(/^\S{1,512}(?=\s)/, '');
  return tail(redactCommandText(window), OUTPUT_TAIL_MAX).toWellFormed();
}

// Never the command or the output: they may hold a secret the redaction missed.
const logFailure = (what, e) => process.stderr.write(`[puppeteer-mcp] vps_run log ${what}: ${e?.message ?? e}\n`);

/**
 * Writes one row for a `vps_run` that reached ssh, then drops the rows older than 30 days (of
 * every server). Two short statements, no transaction, so other sidecar processes wait little.
 * Never throws: what the agent gets back does not depend on the log.
 */
export function recordVpsRun({ serverId, command, result, durationMs }, now = Date.now()) {
  try {
    db()
      .prepare(
        `INSERT INTO server_commands (id, server_id, project_id, run_id, source, command, exit_code, ok,
                                      duration_ms, output_tail, created_at)
         VALUES (?, ?, ?, ?, 'vps_run', ?, ?, ?, ?, ?, ?)`,
      )
      .run(
        randomUUID(),
        serverId,
        process.env.PUPPETEER_PROJECT_ID || null,
        process.env.PUPPETEER_RUN_ID || null,
        storedCommand(command),
        Number.isInteger(result.exitCode) ? result.exitCode : null,
        result.ok ? 1 : 0,
        Math.max(0, Math.round(Number(durationMs) || 0)),
        storedOutput(result.output),
        new Date(now).toISOString(),
      );
  } catch (e) {
    logFailure(`write failed for server ${serverId}`, e);
    return;
  }
  try {
    db().prepare('DELETE FROM server_commands WHERE created_at < ?').run(new Date(now - KEEP_DAYS * DAY_MS).toISOString());
  } catch (e) {
    logFailure('prune failed', e);
  }
}
