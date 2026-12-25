// `mcp_server_propose`: the agent drafts an MCP server when the user asks it to
// add one. It is a PROPOSAL only: written off (`enabled = 0`), marked
// `proposed = 1` (migration 0037), so no run starts it until the user opens it
// in Settings › MCP › Pending review, checks the command, types any key values
// and turns it on. Saving it in the app clears `proposed`.
//
// Secrets never pass through here: env variables and headers come as NAMES
// only (their values live in the OS keychain, typed by the user), and a value
// slipped into the args or the URL is refused rather than stored.
//
// Called from a session of a project (PUPPETEER_PROJECT_ID, like
// lib/session-tools.mjs); the proposing session (PUPPETEER_RUN_ID) is kept so
// the app can show where the proposal came from. Servers themselves are
// app-wide.
//
// The name and transport rules are kept in step BY HAND with `validate_name` /
// `validate_shape` in src-tauri/src/commands/mcp.rs.
//
// No group in lib/feature-groups.mjs: MCP servers are core.

import { randomUUID } from 'node:crypto';
import { db, requireProject, nowRfc3339 } from './store.mjs';

// Unreviewed proposals waiting at once, app-wide: past this they are noise.
export const MAX_PENDING_MCP_PROPOSALS = 10;
const NAME_RE = /^[A-Za-z0-9_-]+$/;
const ENV_NAME_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;
const HEADER_NAME_RE = /^[A-Za-z0-9-]+$/;
// A bare program name or an absolute path; nothing a shell would read as more.
const SHELL_CHARS = /[\s;|&$`<>(){}'"\\*?!#~]/;
// Secret names are matched by whole words (`api_key`, `apiKey`, `GITHUB_TOKEN`),
// never inside a word: `--author` and `--keyboard` are fine.
const SECRET_WORDS = new Set(['token', 'secret', 'password', 'passwd', 'pwd', 'apikey', 'auth', 'credential', 'credentials', 'cookie']);
const KEY_PAIRS = new Set(['api', 'private', 'secret', 'access', 'client']);
// URL query / fragment names that carry a secret on their own.
const URL_SECRET_WORDS = new Set([...SECRET_WORDS, 'key', 'sig', 'signature']);
const SECRET_HEADERS = new Set(['authorization', 'proxy-authorization', 'cookie', 'set-cookie']);
// A value shaped like a credential: an auth scheme, or a well-known key prefix.
const SECRET_VALUE = /^(bearer|basic|token)\s+\S|^(sk|pk|rk)-[\w-]{3,}|^(ghp|gho|ghu|ghs|github_pat)_\w|^xox[abprs]-|^AIza\w|^glpat-/i;
const HEADER_LINE = /^\s*([A-Za-z0-9-]+)\s*:\s*(.*)$/;
const MAX_ARGS = 50;
const MAX_ARG_LEN = 1000;

function names(list, re, label) {
  if (list == null) return [];
  if (!Array.isArray(list)) throw new Error(`\`${label}\` must be a list of names.`);
  const out = [];
  for (const raw of list) {
    const n = typeof raw === 'string' ? raw.trim() : '';
    if (!re.test(n)) {
      throw new Error(`\`${label}\` takes names only (got an entry that is not a plain name); the user types the values in the app.`);
    }
    if (out.includes(n)) throw new Error(`\`${label}\` lists "${n}" twice.`);
    out.push(n);
  }
  return out;
}

/** `--api-key`, `GITHUB_TOKEN`, `apiKey` → lower-case words. */
function wordsOf(name) {
  return name
    .replace(/^-+/, '')
    .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean);
}

/** Whether a flag / variable / parameter name says it holds a secret. */
function secretName(name, words = SECRET_WORDS) {
  const w = wordsOf(name);
  return w.some((x, i) => words.has(x) || (x === 'key' && i > 0 && KEY_PAIRS.has(w[i - 1])));
}

/** Whether `text` is a header line (`Name: value`) that carries a credential. */
function secretHeaderLine(text) {
  const m = HEADER_LINE.exec(text);
  if (!m) return false;
  const [, name, value] = m;
  return SECRET_HEADERS.has(name.toLowerCase()) || secretName(name) || SECRET_VALUE.test(value.trim());
}

/**
 * The command's args. Refuses one that carries a secret: after or inside a flag
 * named like one (`--token x`, `--api-key=x`, `GITHUB_TOKEN=x`), a header line with
 * a credential (`--header "Authorization: Bearer …"`), or a value shaped like a key.
 */
function argsOf(list) {
  if (list == null) return [];
  if (!Array.isArray(list) || list.some((a) => typeof a !== 'string')) throw new Error('`args` must be a list of strings.');
  if (list.length > MAX_ARGS || list.some((a) => a.length > MAX_ARG_LEN)) {
    throw new Error(`\`args\` takes at most ${MAX_ARGS} entries of ${MAX_ARG_LEN} characters.`);
  }
  list.forEach((a, i) => {
    const eq = a.indexOf('=');
    const flag = eq > 0 ? a.slice(0, eq) : a;
    const value = eq > 0 ? a.slice(eq + 1) : '';
    const isFlag = /^-{1,2}[A-Za-z0-9][\w.-]*$/.test(a);
    const valueInline = eq > 0 && /^-{0,2}[A-Za-z_][\w.-]*$/.test(flag) && secretName(flag);
    // `--no-auth x`: a switch that turns something off takes no secret.
    const valueNext = isFlag && wordsOf(a)[0] !== 'no' && secretName(a) && i + 1 < list.length && !list[i + 1].startsWith('-');
    const credential = secretHeaderLine(a) || (eq > 0 && secretHeaderLine(value)) || SECRET_VALUE.test(a) || SECRET_VALUE.test(value);
    if (valueInline || valueNext || credential) {
      const what = credential ? `arg ${i + 1}` : `"${flag}"`;
      throw new Error(`\`args\` looks like it carries a secret (${what}); pass it as an env name in \`env_names\` (or a header name) instead.`);
    }
    // A URL in the args (mcp-remote's endpoint, a database URL, `DATABASE_URL=…`) gets the `url` checks.
    for (const candidate of eq > 0 ? [a, value] : [a]) {
      const reason = urlSecret(parsedUrl(candidate));
      if (reason) throw new Error(`\`args\` has a URL that carries ${reason} (arg ${i + 1}); pass it as an env name in \`env_names\` instead.`);
    }
  });
  return list;
}

function commandOf(raw) {
  const c = typeof raw === 'string' ? raw.trim() : '';
  if (!c) throw new Error('stdio needs `command`: a program name (`npx`, `uvx`, …) or an absolute path.');
  if (SHELL_CHARS.test(c)) {
    throw new Error('`command` must be one program name or absolute path, without spaces or shell characters; put the rest in `args`.');
  }
  if (c.includes('/') && !c.startsWith('/')) throw new Error('`command` must be a bare program name or an absolute path.');
  return c;
}

/** `text` as a URL with an authority (`scheme://…`), else null. */
function parsedUrl(text) {
  if (!/^[A-Za-z][\w+.-]*:\/\//.test(text.trim())) return null;
  try {
    return new URL(text.trim());
  } catch {
    return null;
  }
}

/**
 * What secret URL `u` carries, as words for an error, or null. Any scheme: a
 * password (`postgresql://user:pw@…`, `redis://:pw@…`), a secret query or fragment
 * name, a key-shaped value. http(s) also: a user name, which there is a credential.
 */
function urlSecret(u) {
  if (!u) return null;
  if (u.password) return 'a password';
  if (u.username && /^https?:$/.test(u.protocol)) return 'a user name';
  const fragment = new URLSearchParams(u.hash.replace(/^#/, ''));
  for (const key of [...u.searchParams.keys(), ...fragment.keys()]) {
    if (secretName(key, URL_SECRET_WORDS)) return `a secret in "${key}="`;
  }
  for (const value of [...u.searchParams.values(), ...fragment.values()]) {
    if (SECRET_VALUE.test(value)) return 'a value shaped like a secret';
  }
  return null;
}

function urlOf(raw) {
  const s = typeof raw === 'string' ? raw.trim() : '';
  const u = parsedUrl(s);
  if (!u || !/^https?:$/.test(u.protocol)) throw new Error('http / sse need `url`: an http:// or https:// address.');
  const reason = urlSecret(u);
  if (reason) throw new Error(`\`url\` carries ${reason}; pass a header name in \`header_names\` instead.`);
  return s;
}

/** Insert the proposal; returns its row. Throws, writing nothing, on any bad argument. */
export function proposeMcpServer(args = {}) {
  requireProject();
  if (args.env != null || args.headers != null) {
    throw new Error('Pass env variable and header NAMES in `env_names` / `header_names`; values are never sent through a tool, the user types them in the app.');
  }
  const name = String(args.name ?? '').trim();
  if (!NAME_RE.test(name) || name.length > 100) {
    throw new Error('`name` is required: letters, numbers, hyphens and underscores only (at most 100).');
  }
  const transport = String(args.transport ?? '').trim();
  if (!['stdio', 'http', 'sse'].includes(transport)) throw new Error('`transport` must be one of stdio, http, sse.');
  const description = String(args.description ?? '').trim();
  if (description.length > 500) throw new Error('`description` takes at most 500 characters.');
  const stdio = transport === 'stdio';
  const command = stdio ? commandOf(args.command) : null;
  const cmdArgs = stdio ? argsOf(args.args) : [];
  const url = stdio ? null : urlOf(args.url);
  const envNames = names(args.env_names, ENV_NAME_RE, 'env_names');
  const headerNames = names(args.header_names, HEADER_NAME_RE, 'header_names');
  if (stdio && headerNames.length) throw new Error('`header_names` go with http / sse; a stdio server takes `env_names`.');
  if (!stdio && envNames.length) throw new Error('`env_names` go with stdio; an http / sse server takes `header_names`.');

  const d = db();
  // `name` is unique over every row, the Trash's too (the app restores those by id).
  const taken = d.prepare('SELECT deleted_at IS NOT NULL AS trashed FROM mcp_servers WHERE name = ? COLLATE NOCASE ORDER BY trashed').get(name);
  if (taken?.trashed) {
    throw new Error(`An MCP server named "${name}" is in the Trash; ask the user to restore it or delete it permanently first.`);
  }
  if (taken) {
    throw new Error(`An MCP server named "${name}" already exists; pick another name or ask the user to edit it in Settings › MCP.`);
  }
  const pending = d.prepare('SELECT COUNT(*) AS n FROM mcp_servers WHERE proposed = 1 AND deleted_at IS NULL').get().n;
  if (pending >= MAX_PENDING_MCP_PROPOSALS) {
    throw new Error(`${pending} proposed MCP servers are already waiting for review; ask the user to review or delete them first.`);
  }
  const id = randomUUID();
  const now = nowRfc3339();
  d.prepare(
    `INSERT INTO mcp_servers (id, name, description, transport, command, args, url, env_keys, header_keys, enabled, created_at,
       proposed, proposed_run_id, proposed_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, 1, ?, ?)`,
  ).run(
    id,
    name,
    description,
    transport,
    command,
    JSON.stringify(cmdArgs),
    url,
    JSON.stringify(envNames),
    JSON.stringify(headerNames),
    now,
    process.env.PUPPETEER_RUN_ID || null,
    now,
  );
  return { id, name, transport, command, args: cmdArgs, url, envNames, headerNames };
}

export function mcpProposeTools() {
  return {
    mcp_server_propose: {
      description:
        'Propose an MCP server in the Puppeteer app when the user asks you to add one. ' +
        'It is created OFF: nothing starts it until the user reviews it in Puppeteer → Settings › MCP › Pending review, ' +
        'types any key values and turns it on. ' +
        'Give env variable / header NAMES only (`env_names`, `header_names`), never their values; a value in `args` or the `url` is refused. ' +
        `\`command\` is one program name or absolute path (\`npx\`, \`uvx\`, \`/usr/local/bin/x\`), the rest goes in \`args\`. ` +
        `At most ${MAX_PENDING_MCP_PROPOSALS} proposals wait for review at once. After calling it, tell the user where to review it.`,
      inputSchema: {
        type: 'object',
        properties: {
          name: { type: 'string', description: 'Server name: letters, numbers, hyphens, underscores (e.g. "filesystem").' },
          description: { type: 'string', description: 'One line on what the server does.' },
          transport: { type: 'string', enum: ['stdio', 'http', 'sse'], description: 'stdio = a local process; http / sse = a remote endpoint.' },
          command: { type: 'string', description: 'stdio: the program to start, e.g. "npx".' },
          args: { type: 'array', items: { type: 'string' }, description: 'stdio: its arguments, e.g. ["-y", "@modelcontextprotocol/server-filesystem", "/path"].' },
          url: { type: 'string', description: 'http / sse: the endpoint, http:// or https://.' },
          env_names: { type: 'array', items: { type: 'string' }, description: 'stdio: names of env variables the server needs (e.g. "GITHUB_TOKEN"); no values.' },
          header_names: { type: 'array', items: { type: 'string' }, description: 'http / sse: names of headers it needs (e.g. "Authorization"); no values.' },
        },
        required: ['name', 'transport'],
      },
      handler: (a) => {
        const s = proposeMcpServer(a);
        const target = s.transport === 'stdio' ? [s.command, ...s.args].join(' ') : s.url;
        const keys = [...s.envNames, ...s.headerNames];
        return (
          `Proposed MCP server "${s.name}" (${s.transport}: ${target}). It is OFF and no session starts it until the user reviews it in ` +
          'Puppeteer → Settings › MCP › Pending review' +
          (keys.length ? `, types the values of ${keys.join(', ')}` : '') +
          ' and turns it on. Tell the user that.'
        );
      },
    },
  };
}
