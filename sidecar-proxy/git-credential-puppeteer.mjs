// Puppeteer git credential helper (GĐ4, AU-08).
//
// git invokes a credential helper as `git-credential-<name> <action>` where
// action ∈ {get, store, erase}. A run's git talks to the Puppeteer loopback
// proxy (`url.<proxy>/git/<host>/.insteadOf`); the proxy answers 401 and git
// asks this helper, which returns the run's proxy credential — never an
// upstream token. The proxy injects the account's token app-side.
//
// Hard rules:
//   - `get` answers ONLY for the proxy itself (`protocol=http`, `host` = the
//     host:port of PUPPETEER_PROXY_URL). Any other host (`github.com`, …) gets
//     nothing, so `git credential fill` never prints an upstream PAT.
//   - The helper never talks to the broker, never logs, and never exits
//     non-zero (no credential = print nothing; git then fails auth cleanly).
//   - `store` / `erase` are no-ops.

import { gitAccountSelector } from './shim.mjs'

/** Basic username the proxy reads as "no account picked". */
export const NO_SELECTOR = 'puppeteer'

/**
 * Parse git credential stdin (lines of `key=value`, terminated by a blank line)
 * into a plain object. Unknown keys are kept; array-valued keys (`wwwauth[]`)
 * are ignored. Pure function — no I/O.
 * @param {string} text
 * @returns {Record<string,string>}
 */
export function parseCredentialInput(text) {
  const out = {}
  if (typeof text !== 'string') return out
  for (const rawLine of text.split('\n')) {
    const line = rawLine.replace(/\r$/, '')
    if (line === '') break // blank line terminates the request
    const eq = line.indexOf('=')
    if (eq <= 0) continue // no key, or empty key → skip
    const key = line.slice(0, eq)
    const value = line.slice(eq + 1)
    if (key.endsWith('[]')) continue // multi-valued attrs (e.g. wwwauth[]) unused
    out[key] = value
  }
  return out
}

/**
 * Format a git credential response. Only emits keys with non-empty values,
 * followed by a terminating blank line (git protocol). Pure function.
 * @param {{username?: string, password?: string}} cred
 * @returns {string}
 */
export function formatCredentialOutput(cred) {
  let out = ''
  if (cred && typeof cred.username === 'string' && cred.username !== '') {
    out += `username=${cred.username}\n`
  }
  if (cred && typeof cred.password === 'string' && cred.password !== '') {
    out += `password=${cred.password}\n`
  }
  out += '\n'
  return out
}

/**
 * The credential for a `get` request, or null. Only the proxy of this run
 * (PUPPETEER_PROXY_URL) gets one: its per-run credential as the password, and
 * the account the command picked (`PUPPETEER_GIT_ACCOUNT=work git push`) as
 * the username. Pure.
 * @param {Record<string,string>} fields parsed git credential request
 * @param {Record<string,string|undefined>} env
 * @returns {{username: string, password: string} | null}
 */
export function proxyCredential(fields, env) {
  const token = env.PUPPETEER_PROXY_TOKEN
  if (!env.PUPPETEER_PROXY_URL || !token) return null
  let proxy
  try {
    proxy = new URL(env.PUPPETEER_PROXY_URL)
  } catch {
    return null
  }
  if (proxy.protocol !== 'http:' || fields.protocol !== 'http') return null
  if (!fields.host || fields.host.toLowerCase() !== proxy.host.toLowerCase()) return null
  return { username: gitAccountSelector(env) || NO_SELECTOR, password: token }
}

/**
 * Read all of stdin as a UTF-8 string.
 * @returns {Promise<string>}
 */
function readStdin() {
  return new Promise((resolve) => {
    let buf = ''
    if (process.stdin.isTTY) {
      resolve('')
      return
    }
    process.stdin.setEncoding('utf8')
    process.stdin.on('data', (d) => {
      buf += d
    })
    process.stdin.on('end', () => resolve(buf))
    process.stdin.on('error', () => resolve(buf))
  })
}

/**
 * Credential helper orchestration. Always resolves; never throws to the caller.
 * The entry point calls process.exit(0).
 * @param {string|undefined} action
 */
export async function run(action) {
  // store / erase → no-op. Puppeteer never persists credentials.
  if (action !== 'get') return
  const cred = proxyCredential(parseCredentialInput(await readStdin()), process.env)
  if (cred) process.stdout.write(formatCredentialOutput(cred))
}
