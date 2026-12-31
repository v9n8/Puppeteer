// Shared plumbing for the built-in `google` MCP server (Drive / Gmail / Calendar).
//
// - Auth: every Google API call goes to Puppeteer's loopback proxy
//   (PUPPETEER_PROXY_URL, presenting the run's PUPPETEER_PROXY_TOKEN), which adds
//   the account's short-lived access token app-side and forwards the call to
//   `*.googleapis.com` only. No access token, refresh token or OAuth client
//   secret ever reaches this process: its env and command line are readable by
//   any process of the same user, the agent's own shell included.
// - `gfetch()` / `gapi()`: fetch wrappers over the Google REST APIs.
// - `runServer()`: hand-rolled JSON-RPC 2.0 stdio loop (async handlers), matching
//   the built-in puppeteer server's protocol. Only JSON frames go to stdout; logs to
//   stderr. Zero runtime dependencies (Node 18+ global fetch).

import { AsyncLocalStorage } from 'node:async_hooks';

// The hosts the proxy serves (it refuses any other).
const GOOGLE_HOST = /^([a-z0-9-]+\.)*googleapis\.com$/;

// Connected accounts, from GOOGLE_ACCOUNTS (JSON array of {label,email,default}).
function parseAccounts() {
  const raw = process.env.GOOGLE_ACCOUNTS;
  if (raw) {
    try {
      const arr = JSON.parse(raw);
      if (Array.isArray(arr) && arr.length) return arr;
    } catch { /* fall through */ }
  }
  return [];
}

const ACCOUNTS = parseAccounts();
// Per-tool-call selected account label (set by runServer). Undefined = default.
export const accountCtx = new AsyncLocalStorage();

/** Resolve which account to use for the current call. */
function resolveAccount(label) {
  if (!ACCOUNTS.length) {
    throw new Error('No Google account connected. Add one in Puppeteer Settings → Connections → Add connection.');
  }
  if (label) {
    const found = ACCOUNTS.find((a) => a.label === label || a.email === label);
    if (!found) {
      throw new Error(`Unknown account '${label}'. Connected: ${ACCOUNTS.map((a) => a.label).join(', ')}.`);
    }
    return found;
  }
  return ACCOUNTS.find((a) => a.default) || ACCOUNTS[0];
}

/** List connected accounts (for the `list_accounts` tool). */
export function listAccounts() {
  return ACCOUNTS.map((a) => ({ label: a.label, email: a.email, default: !!a.default }));
}

/** `https://<host>/…` of a Google API as a proxy URL. Throws for any other URL
 *  or when the proxy is not configured. */
export function proxyUrl(url) {
  const base = process.env.PUPPETEER_PROXY_URL;
  if (!base || !process.env.PUPPETEER_PROXY_TOKEN) {
    throw new Error('Puppeteer proxy not configured for this server.');
  }
  const u = new URL(url);
  if (u.protocol !== 'https:' || u.port || !GOOGLE_HOST.test(u.hostname)) {
    throw new Error(`Not a Google API URL: ${u.origin}`);
  }
  return `${base.replace(/\/+$/, '')}/google/${u.hostname}${u.pathname}${u.search}`;
}

/** fetch a Google API URL through the proxy as the current call's account.
 *  `refresh` asks the app for a freshly minted token (the last call got a 401). */
export async function gfetch(url, opts = {}, refresh = false) {
  const account = resolveAccount(accountCtx.getStore());
  const target = proxyUrl(url);
  const headers = {
    ...(opts.headers || {}),
    'X-Puppeteer-Proxy': process.env.PUPPETEER_PROXY_TOKEN,
    // Labels need not be ASCII; the proxy decodes it.
    'X-Puppeteer-Google-Account': encodeURIComponent(account.label),
  };
  if (refresh) headers['X-Puppeteer-Refresh'] = '1';
  try {
    return await fetch(target, { ...opts, headers });
  } catch (e) {
    throw new Error(`Puppeteer proxy unreachable: ${e && e.message ? e.message : e}`);
  }
}

// Google's 403 when the account's token lacks a scope the call needs (e.g. an
// account connected for Calendar only, used by a Drive tool). Drive's
// `insufficientFilePermissions` (no access to that file) must not match.
const SCOPE_INSUFFICIENT = /ACCESS_TOKEN_SCOPE_INSUFFICIENT|insufficientPermissions|insufficient authentication scopes/i;
const SCOPE_HINT =
  '\nHint: this Google account has not granted Puppeteer the access this tool needs (e.g. it was connected for Calendar only). In Puppeteer Settings → Connections, open this Google account, click Validate, then Login to grant it.';

/** Authenticated fetch against a Google API. Throws on non-2xx with a trimmed
 *  body so the model sees the actual error. `raw:true` returns the Response
 *  (for streaming/binary/text downloads); otherwise JSON or text is returned. */
export async function gapi(url, opts = {}) {
  const { method = 'GET', headers = {}, body, raw = false } = opts;
  const send = (refresh) => gfetch(url, { method, headers, body }, refresh);
  let res = await send(false);
  // A cached token can die early (revoked, or the machine slept past its
  // expiry): retry once with a freshly minted one.
  if (res.status === 401) res = await send(true);
  if (!res.ok) {
    let text = '';
    try {
      text = await res.text();
    } catch {}
    // Match the whole body: the trimmed detail can cut off Google's `details[]`.
    const hint = res.status === 403 && SCOPE_INSUFFICIENT.test(text) ? SCOPE_HINT : '';
    throw new Error(`${method} ${url.split('?')[0]} → ${res.status}: ${text.slice(0, 500)}${hint}`);
  }
  if (raw) return res;
  const ct = res.headers.get('content-type') || '';
  return ct.includes('application/json') ? res.json() : res.text();
}

/** Hand-rolled JSON-RPC 2.0 stdio server. `tools` is a map of
 *  { name: { description, inputSchema, handler(args) -> string|Promise<string> } }.
 *  With `multiAccount: true`, every tool gains an optional `account` argument
 *  (which connected account to act as), a `list_accounts` tool is added, and each
 *  handler runs inside the account context so gfetch() picks the right
 *  account automatically. */
export function runServer({ serverInfo, tools, multiAccount = false }) {
  const DEFAULT_PROTOCOL = '2025-06-18';

  if (multiAccount) {
    for (const t of Object.values(tools)) {
      t.inputSchema = t.inputSchema || { type: 'object', properties: {} };
      t.inputSchema.properties = t.inputSchema.properties || {};
      if (!t.inputSchema.properties.account) {
        t.inputSchema.properties.account = {
          type: 'string',
          description: 'Which connected Google account (its label or email). Omit to use the default account.',
        };
      }
    }
    tools.list_accounts = {
      description: 'List the connected Google accounts (label, email, which is default). Use a label as the `account` argument on other tools.',
      inputSchema: { type: 'object', properties: {} },
      handler: () => {
        const rows = listAccounts();
        return rows.length
          ? rows.map((a) => `- ${a.label}${a.email ? ` <${a.email}>` : ''}${a.default ? ' (default)' : ''}`).join('\n')
          : 'No accounts connected.';
      },
    };
  }

  const log = (...a) => process.stderr.write(`[${serverInfo.name}-mcp] ${a.join(' ')}\n`);
  const send = (msg) => process.stdout.write(`${JSON.stringify(msg)}\n`);
  const reply = (id, result) => send({ jsonrpc: '2.0', id, result });
  const replyError = (id, code, message) => send({ jsonrpc: '2.0', id, error: { code, message } });

  async function handle(msg) {
    const { id, method, params } = msg;
    const isRequest = id !== undefined && id !== null;
    switch (method) {
      case 'initialize':
        reply(id, {
          protocolVersion: (params && params.protocolVersion) || DEFAULT_PROTOCOL,
          capabilities: { tools: { listChanged: false } },
          serverInfo,
        });
        return;
      case 'notifications/initialized':
      case 'notifications/cancelled':
        return;
      case 'ping':
        if (isRequest) reply(id, {});
        return;
      case 'tools/list':
        reply(id, {
          tools: Object.entries(tools).map(([name, t]) => ({
            name,
            description: t.description,
            inputSchema: t.inputSchema,
          })),
        });
        return;
      case 'tools/call': {
        const name = params && params.name;
        const tool = tools[name];
        if (!tool) {
          replyError(id, -32602, `Unknown tool: ${name}`);
          return;
        }
        try {
          const args = (params && params.arguments) || {};
          const text = multiAccount
            ? await accountCtx.run(args.account, () => tool.handler(args))
            : await tool.handler(args);
          reply(id, { content: [{ type: 'text', text: String(text) }] });
        } catch (e) {
          reply(id, {
            content: [{ type: 'text', text: `Error: ${e && e.message ? e.message : e}` }],
            isError: true,
          });
        }
        return;
      }
      case 'resources/list':
        reply(id, { resources: [] });
        return;
      case 'prompts/list':
        reply(id, { prompts: [] });
        return;
      default:
        if (isRequest) replyError(id, -32601, `Method not found: ${method}`);
    }
  }

  let buffer = '';
  // Calls still awaiting Google or the proxy when stdin closes must answer
  // before the process exits (same as sidecar-mcp/index.mjs).
  let inflight = 0;
  let stdinEnded = false;
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', (chunk) => {
    buffer += chunk;
    let nl;
    while ((nl = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, nl).trim();
      buffer = buffer.slice(nl + 1);
      if (!line) continue;
      let msg;
      try {
        msg = JSON.parse(line);
      } catch (e) {
        log('failed to parse line:', e.message);
        continue;
      }
      inflight += 1;
      Promise.resolve(handle(msg))
        .catch((e) => {
          log('handler crashed:', e && e.stack ? e.stack : e);
          if (msg && msg.id != null) replyError(msg.id, -32603, 'Internal error');
        })
        .finally(() => {
          inflight -= 1;
          if (stdinEnded && inflight === 0) process.exit(0);
        });
    }
  });
  process.stdin.on('end', () => {
    stdinEnded = true;
    if (inflight === 0) process.exit(0);
  });
  process.on('SIGTERM', () => process.exit(0));
  process.on('SIGINT', () => process.exit(0));
  log('ready');
}
