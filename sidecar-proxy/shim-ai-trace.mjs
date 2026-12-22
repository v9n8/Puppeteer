// AI-trace scan of what a gh / glab write command is about to post (PR, MR,
// issue, comment, release text, `api` fields). The shim runs it only when the
// run was started with the guard on (`PUPPETEER_AI_TRACE_GUARD=1`, see
// `ai_trace_hooks` in commands/runs/start_wiring.rs) and sends the hits as
// `ai_trace_hits`; the broker denies such a request before any approval prompt
// (`broker/policy/ai_trace.rs`). Read commands are never scanned and their stdin
// is left alone. The guard targets habits, not a hostile agent.

import path from 'node:path'
import { findAiTraces, excerpt } from './ai-trace.mjs'

export const MAX_STDIN = 4 * 1024 * 1024
const MAX_HITS = 5

// The verbs that post text, per tool and command group, with their built-in
// aliases: gh from `gh <group> <verb> --help` (gh 2.103.3: `pr new`, `issue
// new`, `release new`); glab from docs.gitlab.com/cli (`mr|issue create` →
// `new`, `note` → `comment`, `mr merge` → `accept`).
const WRITE_VERBS = {
  gh: {
    pr: ['create', 'new', 'edit', 'comment', 'review', 'merge', 'close'],
    issue: ['create', 'new', 'edit', 'comment', 'close', 'reopen'],
    release: ['create', 'new', 'edit'],
    discussion: ['create', 'edit', 'comment'],
  },
  glab: {
    mr: ['create', 'new', 'update', 'note', 'comment', 'merge', 'accept', 'close'],
    issue: ['create', 'new', 'update', 'note', 'comment', 'close'],
    release: ['create', 'update'],
  },
}
// gh's own top-level commands in gh 2.103.3: `gh --help`, the ALIASES of each
// (`cs`, `ext`, `at`, …), help topics, and hidden commands that answer `--help`
// (`actions`, `version`, `a11y`, cobra's `__complete`, …). Any other first word
// is an alias the user set (`gh alias set`) or an extension; what it expands to
// is unknown here, so its whole argv is scanned like a write command's. glab
// aliases are not resolved (known limit): glab has no fixed list checked here.
const GH_COMMANDS = new Set([
  'a11y', 'accessibility', 'actions', 'agent', 'agent-task', 'agent-tasks', 'agents', 'alias', 'api', 'at',
  'attestation', 'auth', 'browse', 'cache', 'co', 'codespace', 'completion', 'config', 'copilot', 'credits',
  'cs', 'discussion', 'environment', 'exit-codes', 'ext', 'extension', 'extensions', 'formatting', 'gist',
  'gpg-key', 'help', 'issue', 'label', 'licenses', 'mintty', 'org', 'pr', 'preview', 'project', 'reference',
  'release', 'repo', 'rs', 'ruleset', 'run', 'search', 'secret', 'skill', 'skills', 'ssh-key', 'status',
  'variable', 'version', 'workflow', '__complete', '__completeNoDesc',
])
// Flags whose value is a FILE holding the text to post ('-' = stdin). Outside
// `api`, `-F` is gh's `--body-file` / `--notes-file`.
const FILE_FLAGS = new Set(['--body-file', '--notes-file', '--description-file', '--input'])
// File names that are the command's own stdin: read once for the scan and
// relayed, like `-` (`fs.readFileSync('/dev/stdin')` would eat the body).
const STDIN_PATHS = new Set(['-', '/dev/stdin', '/dev/fd/0', '/proc/self/fd/0'])
const API_FIELD_FLAGS = new Set(['-f', '-F', '--field', '--raw-field'])
const METHOD_FLAGS = new Set(['-X', '--method'])
// A per-command flag that may come before the verb (`gh pr -R o/r create`).
const REPO_FLAGS = new Set(['-R', '--repo'])
const FLAG_NAME = /^--?[A-Za-z][\w-]*$/

/** `--flag=value` / `-Fvalue` → flag + attached value (null when none). */
function splitFlag(a) {
  if (a.startsWith('--')) {
    const eq = a.indexOf('=')
    return eq > 0 ? { flag: a.slice(0, eq), value: a.slice(eq + 1) } : { flag: a, value: null }
  }
  if (/^-[A-Za-z]./.test(a)) return { flag: a.slice(0, 2), value: a.slice(2).replace(/^=/, '') }
  return { flag: a, value: null }
}

/** Index of each positional token (a repo flag's value is not one). */
function positionals(argv) {
  const out = []
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]
    if (a === '--') break
    if (REPO_FLAGS.has(a)) {
      i++
      continue
    }
    if (!a.startsWith('-')) out.push(i)
  }
  return out
}

/**
 * Where the posted text starts in `argv` (just after the verb), or -1 when the
 * command posts nothing. `api` posts when its method is not GET / HEAD, or
 * when it has a field or an input (gh / glab then default to POST).
 * @param {string} tool
 * @param {string[]} argv
 */
export function writeStart(tool, argv) {
  const pos = positionals(argv)
  if (pos.length === 0) return -1
  const group = argv[pos[0]]
  if (group === 'api') {
    let method = null
    let body = false
    for (let i = 0; i < argv.length; i++) {
      const { flag, value } = splitFlag(argv[i])
      if (METHOD_FLAGS.has(flag)) method = String(value ?? argv[i + 1] ?? '').toUpperCase()
      if (API_FIELD_FLAGS.has(flag) || flag === '--input') body = true
    }
    const writes = method ? method !== 'GET' && method !== 'HEAD' : body
    return writes ? pos[0] + 1 : -1
  }
  if (tool === 'gh' && !GH_COMMANDS.has(group)) return pos[0] + 1
  const verbs = WRITE_VERBS[tool]?.[group]
  if (!verbs || pos.length < 2 || !verbs.includes(argv[pos[1]])) return -1
  return pos[1] + 1
}

/**
 * The text a write command posts: its argv after the verb (flag values, api
 * field values) and the files it reads it from.
 * @param {string} tool
 * @param {string[]} argv
 * @returns {{inline: {where: string, text: string}[], files: {where: string, path: string}[]} | null}
 */
export function postedText(tool, argv) {
  const start = writeStart(tool, argv)
  if (start < 0) return null
  const isApi = argv[positionals(argv)[0]] === 'api'
  const inline = []
  const files = []
  for (let i = start; i < argv.length; i++) {
    const a = argv[i]
    const { flag, value } = splitFlag(a)
    if (!FLAG_NAME.test(flag)) {
      // A value (it may start with '-' itself: `--body "- item…"`), named by its flag.
      const prev = splitFlag(argv[i - 1] ?? '')
      inline.push({ where: FLAG_NAME.test(prev.flag) && prev.value === null ? prev.flag : 'argument', text: a })
      continue
    }
    const isFile = FILE_FLAGS.has(flag) || (flag === '-F' && !isApi)
    const isField = isApi && API_FIELD_FLAGS.has(flag)
    if (!isFile && !isField) {
      if (value !== null) inline.push({ where: flag, text: value })
      continue
    }
    const v = value ?? argv[++i]
    if (v === undefined) continue
    if (isFile) {
      files.push({ where: flag, path: v })
      continue
    }
    const eq = v.indexOf('=')
    const fieldValue = eq >= 0 ? v.slice(eq + 1) : v
    const where = eq >= 0 ? `${flag} ${v.slice(0, eq)}` : flag
    // `-F key=@file` reads the value from a file (`@-` = stdin); `-f` is raw.
    if ((flag === '-F' || flag === '--field') && fieldValue.startsWith('@')) {
      files.push({ where, path: fieldValue.slice(1) })
    } else {
      inline.push({ where, text: fieldValue })
    }
  }
  return { inline, files }
}

/**
 * The AI traces a gh / glab write command would post, as short labels (at most
 * 5), or null for a command that posts nothing. A file or stdin that cannot be
 * read is a hit too (fail-closed: what it holds is unknown).
 * @param {string} tool
 * @param {string[]} argv
 * @param {{cwd: string, readFile: (absPath: string) => string, readStdin: () => Promise<string>}} io
 * @returns {Promise<string[]|null>}
 */
export async function aiTraceHits(tool, argv, io) {
  const posted = postedText(tool, argv)
  if (!posted) return null
  const hits = []
  const add = (label) => {
    const s = excerpt(label)
    if (!hits.includes(s)) hits.push(s)
  }
  for (const { where, text } of posted.inline) {
    for (const h of findAiTraces(text)) add(`${where}: ${h.text}`)
  }
  let stdin = null
  for (const { where, path: p } of posted.files) {
    let text
    try {
      if (STDIN_PATHS.has(p)) {
        stdin ??= io.readStdin()
        text = await stdin
      } else {
        text = io.readFile(path.resolve(io.cwd || '.', p))
      }
    } catch (e) {
      const what = STDIN_PATHS.has(p) ? 'stdin' : p
      add(
        e?.code === 'TOO_LARGE'
          ? `${where} ${what}: larger than ${MAX_STDIN} bytes, too large to check it for AI traces`
          : `${where}: cannot read ${what} to check it for AI traces (${e?.code || e?.message || 'error'})`,
      )
      continue
    }
    for (const h of findAiTraces(text)) add(`${where} ${STDIN_PATHS.has(p) ? 'stdin' : p}: ${h.text}`)
  }
  return hits.slice(0, MAX_HITS)
}

/**
 * All of `stream`, failing with code TOO_LARGE past `max` bytes.
 * @param {NodeJS.ReadableStream} stream
 * @param {number} [max]
 * @returns {Promise<Buffer>}
 */
export function readCapped(stream, max = MAX_STDIN) {
  return new Promise((resolve, reject) => {
    const chunks = []
    let size = 0
    const onData = (c) => {
      const buf = Buffer.isBuffer(c) ? c : Buffer.from(c)
      size += buf.length
      if (size > max) {
        stream.off('data', onData)
        stream.pause()
        return reject(Object.assign(new Error('stdin too large'), { code: 'TOO_LARGE' }))
      }
      chunks.push(buf)
    }
    stream.on('data', onData)
    stream.once('end', () => resolve(Buffer.concat(chunks)))
    stream.once('error', reject)
  })
}
