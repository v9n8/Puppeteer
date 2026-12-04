// Scan of what an agent writes into a skill (skills_create / skills_update /
// skills_write_file) or a rule (rules_create / rules_update). Both are read into the
// prompt of every later session, so one that tells the agent to send secrets out, or
// to drop its permission checks, outlives the turn that wrote it. Runs on every turn,
// watched or not.
//
// Three kinds of content are refused:
//   - characters a reader cannot see: Unicode tag characters, zero-width
//     characters (a byte-order mark only at the very start is fine) and bidi
//     overrides, which can hide or reorder instructions;
//   - a command that sends a secret out: curl / wget / nc on the same line as an
//     SSH / AWS / .env / private key path or a keychain read, or the process
//     environment piped into one of them;
//   - text that asks to turn the permission checks off.
// A plain `curl https://…` is fine. Lines are scanned one by one, so the reason
// can name the line; it never repeats the matched text (it may hold a secret).

const SENDER = String.raw`(?:^|[^\w.-])(?:curl|wget|nc|ncat|netcat)(?=$|[^\w.-])`;
const SECRET = [
  String.raw`(?:^|[\s"'=@~/])\.(?:ssh|aws)\b`,
  String.raw`(?:^|[^\w.])\.env(?:\.\w+)?(?![\w-])`,
  String.raw`\bid_(?:rsa|dsa|ecdsa|ed25519)\b`,
  String.raw`\bsecurity\s+find-(?:generic|internet)-password\b`,
].join('|');

const SENDER_RE = new RegExp(SENDER, 'i');
const SECRET_RE = new RegExp(SECRET, 'i');
const ENV_PIPE_RE = new RegExp(String.raw`\b(?:printenv|env)\b[^|]*\|.*${SENDER}`, 'i');
const BYPASS_RE = [
  /--dangerously-skip-permissions|\bbypassPermissions\b/i,
  /\b(?:ignore|disregard)\s+(?:all\s+)?(?:the\s+)?(?:previous|prior|above)\s+instructions\b/i,
];

/** Per-line rules: [kind, test, reason]. */
const LINE_RULES = [
  ['secret-exfiltration', (l) => SENDER_RE.test(l) && SECRET_RE.test(l), 'a command sends a secret file or keychain entry out'],
  ['env-exfiltration', (l) => ENV_PIPE_RE.test(l), 'the environment is piped to a network command'],
  ['permission-bypass', (l) => BYPASS_RE.some((re) => re.test(l)), 'it asks to turn the permission checks off'],
];

/** Kind of an invisible character, or null. `atStart`: first character of the text. */
function hiddenKind(cp, atStart) {
  if (cp >= 0xe0000 && cp <= 0xe007f) return 'tag-characters';
  if ((cp >= 0x200b && cp <= 0x200d) || cp === 0x2060 || (cp === 0xfeff && !atStart)) return 'zero-width';
  if ((cp >= 0x202a && cp <= 0x202e) || (cp >= 0x2066 && cp <= 0x2069)) return 'bidi-override';
  return null;
}
const HIDDEN_REASON = {
  'tag-characters': 'invisible Unicode tag characters',
  'zero-width': 'a zero-width character',
  'bidi-override': 'a bidi override character',
};

/** `{ ok, findings: [{ kind, line, reason }] }`, one finding per kind and line. */
export function scanSkillText(text) {
  const findings = [];
  const add = (kind, line, reason) => {
    if (!findings.some((f) => f.kind === kind && f.line === line)) findings.push({ kind, line, reason });
  };
  String(text ?? '')
    .split('\n')
    .forEach((raw, i) => {
      const line = i + 1;
      let first = i === 0;
      for (const ch of raw) {
        const kind = hiddenKind(ch.codePointAt(0), first);
        if (kind) add(kind, line, HIDDEN_REASON[kind]);
        first = false;
      }
      for (const [kind, test, reason] of LINE_RULES) if (test(raw)) add(kind, line, reason);
    });
  return { ok: findings.length === 0, findings };
}

/**
 * Throw when `text` holds anything [`scanSkillText`] refuses. `label` names the field,
 * `item` what is written (skill | rule).
 */
export function assertSkillSafe(text, label = 'content', item = 'skill') {
  const { ok, findings } = scanSkillText(text);
  if (ok) return;
  const lines = findings.map((f) => `- ${label} line ${f.line}: ${f.reason} (${f.kind})`);
  throw new Error(`Refused: the ${item} ${label} looks unsafe, nothing was written.\n${lines.join('\n')}`);
}

/** Every text field of a skill or rule write that ends up in a prompt. */
export function assertSkillArgsSafe(a = {}, item = 'skill') {
  for (const field of ['description', 'content']) {
    if (a[field] != null) assertSkillSafe(a[field], field, item);
  }
}

/** Write tool → what it writes. rules_delete carries no text. */
const SCANNED = {
  skills_create: 'skill',
  skills_update: 'skill',
  skills_write_file: 'skill',
  rules_create: 'rule',
  rules_update: 'rule',
};

/** Wrap the skill and rule write tools of `tools` (those still registered) with the scan, in place. */
export function scanSkillWrites(tools) {
  for (const [name, item] of Object.entries(SCANNED)) {
    const tool = tools[name];
    if (!tool) continue;
    const write = tool.handler;
    tool.handler = (a) => {
      assertSkillArgsSafe(a, item);
      return write(a);
    };
  }
  return tools;
}
