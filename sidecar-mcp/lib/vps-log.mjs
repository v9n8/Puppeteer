// The per-server log of `vps_run` (table `server_commands`, read by the app's Activity tab of a
// server, src-tauri/src/commands/vps_server_commands.rs). One row per call that reached ssh, kept
// 30 days. The command and the output come from the agent and the server, so both are redacted
// before they are cut and stored.

import { randomUUID } from 'node:crypto';
import { db } from './store.mjs';
import { isReference, maskValue, redactLog, stripAnsi } from './dev-servers.mjs';

export const COMMAND_MAX = 4096;
export const OUTPUT_TAIL_MAX = 2048;
export const KEEP_DAYS = 30;
const DAY_MS = 86_400_000;
// Bounds the regex work on a 4 MiB output; the stored text is far smaller.
const REDACT_WINDOW = 16_384;
const REDACTED = '[redacted]';

// redactLog has no rule for password flags, and it also feeds the dev-server logs, so these
// shell rules stay here. Only the flags that always take a secret: `-p` is a password for mysql /
// mariadb (attached only: `mysql -p shop` asks for one) and sshpass, `-u user:pass` for curl, and
// `-p` means something else for `mkdir -p`, `ssh -p 22` or `cp -pr`. The program word may sit
// anywhere (`docker exec -it db mysql`, `ssh h "mysql …"`); a mysql or curl word with a path
// counts only when the path ends in `bin/` (`tar -C /var/lib/mysql -pxf` names a data dir).
// Every flag among the first 33 words of the same command counts (`mysql shop -pX`, and both of
// `curl -u a h -u b:c`, curl takes the last): a word ends at an unquoted blank, `;&|()` or a
// newline no `\` continues, so `mysql -V` then `ls -pa` on the next line stays kept. A container
// named `mysql` (`docker exec mysql mkdir -pv`) reads the same way and is over-masked. Linear
// time on a crafted line: the command's words are taken greedily and never retried (they stop at
// those ends or at the next program word, at most 33 or 34), and each part of a word starts with
// its own character (a quote, `\` escaping the next one, or anything else), so a word parses one
// way only. `\(` is a literal `(` (`-pab\(cd` is one word); `\` + newline continues the line.
// `\"` inside double quotes is a quote, not the end (`-p"ab\" S3cret"` is one value); single
// quotes have no escapes in a shell.
const DOUBLE_QUOTED = String.raw`"(?:[^"\\]|\\[\s\S])*"`;
const VALUE = String.raw`((?:${DOUBLE_QUOTED}|'[^']*'|[^\s"';&|)])+)`;
const PROGRAM_START = String.raw`(?:^|[\s;&|("'])`;
const BIN_PATH = String.raw`(?:[^\s;&|"'(]*\bs?bin/)?`;
const MYSQL_WORD = String.raw`${BIN_PATH}(?:mysqldump|mariadb-dump|mysql|mariadb)(?=\s)`;
const CURL_WORD = String.raw`${BIN_PATH}curl(?=\s)`;
const SSHPASS_WORD = String.raw`(?:[^\s;&|"'(]*/)?sshpass(?=\s)`;
const GAP = String.raw`(?:[ \t]|\\\r?\n)+`;
const WORD = String.raw`(?:[^\s;&|()"'\\]|\\[^\r\n]|${DOUBLE_QUOTED}|'[^']*')+`;
// The program word, then its words: up to 33, or 34 for curl so a flag at 33 keeps its value.
const commandRule = (program, max) =>
  new RegExp(String.raw`(${PROGRAM_START}${program})((?:${GAP}(?!${program})${WORD}){0,${max}})`, 'g');
const GAP_WORD_RE = new RegExp(String.raw`(${GAP})(${WORD})`, 'g');
// sshpass options before the wrapped command: -f / -d / -P take a value, -e / -v / -h / -V none.
const SSHPASS_OPTIONS = String.raw`(?:\s+(?:-[fdP](?:${WORD}|\s+(?!${SSHPASS_WORD})${WORD})|-[evhV]+)){0,32}`;
const PASSWORD_FLAG_RULES = [
  new RegExp(String.raw`(--(?:password|passwd|passphrase|pass|token|secret|api-?key)(?:=|\s+))${VALUE}`, 'gi'),
  new RegExp(String.raw`(${PROGRAM_START}${SSHPASS_WORD}${SSHPASS_OPTIONS}\s+-p\s*)${VALUE}`, 'g'),
];
const MYSQL_RULE = commandRule(MYSQL_WORD, 33);
const CURL_RULE = commandRule(CURL_WORD, 34);
// curl's `-u` / `-U` / `--user` / `--proxy-user`: alone, its value is the next word; `-u` or a
// cluster ending in it (`-sSu`) may also hold it (`-uuser:pass`). `--user-agent` is another flag.
const CURL_USER_FLAG_RE = /^(?:-[A-Za-z]*[uU]|--(?:proxy-)?user)$/;
const CURL_USER_ATTACHED_RE = /^(-[A-Za-z]*[uU])(.+)$/s;

// A shell reference is kept, like redactLog does.
const maskFlagValue = (value) => (isReference(value) ? value : maskValue(value));

const ONE_CHUNK_RE = new RegExp(String.raw`^(?:${DOUBLE_QUOTED}|'[^']*')$`);
// Only the password after the first `:`; `-u user` (curl prompts) or a pure `$PASS` reference
// stays, but not in single quotes (no expansion: `'admin:$ecret'` is the password itself).
const maskUserPass = (value) => {
  const q = ONE_CHUNK_RE.test(value) ? value[0] : '';
  const body = q ? value.slice(1, -1) : value;
  const at = body.indexOf(':');
  if (at < 0 || at === body.length - 1 || (q !== "'" && isReference(body.slice(at + 1)))) return value;
  return `${q}${body.slice(0, at + 1)}${REDACTED}${q}`;
};

// mysql: every `-p` word with an attached value (`-p` alone asks for the password).
const maskMysqlWords = (words) =>
  words.replace(GAP_WORD_RE, (all, gap, word) => (/^-p./s.test(word) ? `${gap}-p${maskFlagValue(word.slice(2))}` : all));

const maskCurlWords = (words) => {
  let valueNext = false;
  return words.replace(GAP_WORD_RE, (all, gap, word) => {
    const isValue = valueNext;
    valueNext = CURL_USER_FLAG_RE.test(word);
    if (isValue) return `${gap}${maskUserPass(word)}`;
    const attached = valueNext ? null : CURL_USER_ATTACHED_RE.exec(word);
    return attached ? `${gap}${attached[1]}${maskUserPass(attached[2])}` : all;
  });
};

/** redactLog plus the password flags of a shell command. */
export function redactCommandText(text) {
  let out = redactLog(String(text ?? ''));
  for (const re of PASSWORD_FLAG_RULES) out = out.replace(re, (_, flag, value) => `${flag}${maskFlagValue(value)}`);
  out = out.replace(MYSQL_RULE, (_, program, words) => `${program}${maskMysqlWords(words)}`);
  return out.replace(CURL_RULE, (_, program, words) => `${program}${maskCurlWords(words)}`);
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

/** The last 2048 units of the redacted output, or null when there is none. Terminal escapes go
 *  first, as for the dev-server logs: `password=ESC[1mS3cret` would hide the secret's shape. */
export function storedOutput(output) {
  const s = String(output ?? '');
  if (!s) return null;
  let window = tail(s, REDACT_WINDOW);
  if (window.length < s.length) window = window.replace(/^\S{1,512}(?=\s)/, '');
  return tail(redactCommandText(stripAnsi(window)), OUTPUT_TAIL_MAX).toWellFormed();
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
