// Client of the app's broker for the tools that read lists only the app holds
// (lib/github-inbox-tools.mjs). The broker listens on a Unix socket, or on a named
// pipe `\\.\pipe\…` on Windows: both are a path for net.createConnection, taken
// from the env as is. A request names the project and run and carries the run's
// secret (PUPPETEER_BROKER_AUTH: Claude's servers inherit it, Codex forwards it by
// name); the broker denies any other. Never log the request: it holds the secret.

import { createConnection } from 'node:net';
import { StringDecoder } from 'node:string_decoder';

export const NOT_CONFIGURED = 'Puppeteer broker is not configured for this run.';
export const NO_ANSWER = 'the app did not answer in time';
const NEEDED = ['PUPPETEER_BROKER_SOCK', 'PUPPETEER_PROJECT_ID', 'PUPPETEER_RUN_ID', 'PUPPETEER_BROKER_AUTH'];
/** Bytes received before a reply line ends: past this the reply is refused. */
const MAX_REPLY = 4 * 1024 * 1024;

/**
 * Send one request; resolves to the broker's reply (`{ decision, reason?, data? }`).
 * Rejects without connecting when the env lacks a value, and after `timeoutMs`
 * (under the engines' own MCP call timeouts) when the app does not answer.
 * @param {string} tool
 * @param {string[]} argv
 * @param {{ timeoutMs?: number, env?: Record<string, string|undefined> }} [opts]
 */
export function askBroker(tool, argv, { timeoutMs = 40_000, env = process.env } = {}) {
  if (NEEDED.some((k) => !env[k])) return Promise.reject(new Error(NOT_CONFIGURED));
  const req = {
    project_id: env.PUPPETEER_PROJECT_ID,
    run_id: env.PUPPETEER_RUN_ID,
    run_secret: env.PUPPETEER_BROKER_AUTH,
    tool,
    argv,
  };
  return new Promise((resolve, reject) => {
    const conn = createConnection(env.PUPPETEER_BROKER_SOCK);
    const decoder = new StringDecoder('utf8');
    let buf = '';
    let received = 0;
    let done = false;
    const finish = (err, reply) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      conn.destroy();
      if (err) reject(err);
      else resolve(reply);
    };
    const timer = setTimeout(() => finish(new Error(NO_ANSWER)), timeoutMs);
    conn.on('connect', () => conn.write(`${JSON.stringify(req)}\n`));
    conn.on('data', (chunk) => {
      received += chunk.length;
      buf += decoder.write(chunk);
      const nl = buf.indexOf('\n');
      if (nl >= 0) {
        let reply;
        try {
          reply = JSON.parse(buf.slice(0, nl));
        } catch {
          finish(new Error('the app sent an unreadable reply'));
          return;
        }
        finish(null, reply);
      } else if (received > MAX_REPLY) {
        finish(new Error('the app sent a reply that is too large'));
      }
    });
    conn.on('error', (e) => finish(new Error(`the app could not be reached (${e.code || e.message})`)));
    conn.on('close', () => finish(new Error('the app closed the connection without answering')));
  });
}
