// Puppeteer per-run git hooks: keep AI traces out of commits and pushes.
//
// A run's git gets `core.hooksPath=<shim dir>/git-hooks` (GIT_CONFIG_* env, see
// `wire_git_config` in commands/runs/start_wiring.rs). Every wrapper there
// sources `git-hooks/puppeteer-chain.sh`, which runs this file for three hooks
// and then hands over to the repo's own hook:
//
//   prepare-commit-msg <file> …  strip trace lines from the message in place; it
//   commit-msg <file>             also runs under `git commit --no-verify`, so a
//                                 `-m` trace is cleaned even then. A subject that
//                                 is a trace fails the commit.
//   pre-push <remote> <url>       refuse a push whose not-yet-published commits
//                                 still carry a trace (amend / cherry-pick /
//                                 rebase can bring one back). Refs come on stdin.
//
// Known limit: `git push --no-verify` and `git -c core.hooksPath=…` skip this.

import fs from 'node:fs'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { findAiTraces, stripAiTraces, excerpt } from './ai-trace.mjs'

const ZERO_SHA = /^0+$/
// A hook's stderr stays short: a head line and at most 4 more.
const MAX_LINES = 5

/** `head`, then `items` cut so the whole is at most MAX_LINES lines. */
export function cappedLines(head, items) {
  const room = MAX_LINES - 1
  const shown = items.length > room ? items.slice(0, room - 1) : items
  const more = items.length - shown.length
  return [head, ...shown, ...(more ? [`  … and ${more} more`] : [])].join('\n') + '\n'
}

/**
 * prepare-commit-msg / commit-msg: rewrite the message file without its trace
 * lines. Returns the hook's exit code.
 * @param {string} file
 * @param {{write: (s: string) => unknown}} stderr
 */
export function cleanMessageFile(file, stderr) {
  let text
  try {
    text = fs.readFileSync(file, 'utf8')
  } catch (e) {
    stderr.write(`puppeteer: cannot read the commit message to check it for AI traces (${e.code || e.message})\n`)
    return 1
  }
  const { text: cleaned, removed, subjectTrace } = stripAiTraces(text)
  if (subjectTrace) {
    stderr.write(
      `puppeteer: commit refused — the subject line is an AI trace: "${excerpt(subjectTrace)}". ` +
        'Write a subject that says what the change does.\n',
    )
    return 1
  }
  if (removed.length === 0) return 0
  fs.writeFileSync(file, cleaned)
  stderr.write(cappedLines('puppeteer: removed AI trace line(s) from the commit message:', removed.map((l) => `  - ${excerpt(l)}`)))
  return 0
}

/**
 * pre-push stdin: `<local ref> <local sha> <remote ref> <remote sha>` per line.
 * @param {string} input
 */
export function parsePushRefs(input) {
  return String(input)
    .split('\n')
    .map((l) => l.trim().split(/\s+/))
    .filter((p) => p.length === 4)
    .map(([localRef, localSha, remoteRef, remoteSha]) => ({ localRef, localSha, remoteRef, remoteSha }))
}

/**
 * Commits a push adds that no remote has yet, with their trace lines. Commits
 * already published anywhere are not this push's to fix (and must not be
 * rewritten), so `--not --remotes` (any remote: `git push <url>` names none).
 * @param {{localSha: string, remoteSha: string}[]} refs
 * @param {(args: string[]) => string} git returns stdout, throws on failure
 * @returns {{sha: string, subject: string, hits: string[]}[]}
 */
export function findTracedCommits(refs, git) {
  const out = []
  const seen = new Set()
  for (const ref of refs) {
    if (ZERO_SHA.test(ref.localSha)) continue // a deletion adds nothing
    const base = ['log', '-z', '--format=%H%x00%B', ref.localSha, '--not', '--remotes']
    let log
    try {
      // The remote's old tip, when this clone has it, is published too.
      log = git(ZERO_SHA.test(ref.remoteSha) ? base : [...base, ref.remoteSha])
    } catch {
      log = git(base) // an old tip this clone never fetched (force push)
    }
    // `-z` ends each commit with NUL and the format puts one NUL inside: pairs.
    const parts = log.split('\0')
    for (let i = 0; i + 1 < parts.length; i += 2) {
      const sha = parts[i].replace(/^\n+/, '')
      const body = parts[i + 1]
      if (!sha || seen.has(sha)) continue
      seen.add(sha)
      const hits = findAiTraces(body).map((h) => h.text)
      if (hits.length) out.push({ sha, subject: body.split('\n')[0], hits })
    }
  }
  return out
}

/**
 * pre-push: refuse when an unpublished commit carries a trace. Returns the exit code.
 * @param {string} input
 * @param {(args: string[]) => string} git
 * @param {{write: (s: string) => unknown}} stderr
 */
export function checkPush(input, git, stderr) {
  let traced
  try {
    traced = findTracedCommits(parsePushRefs(input), git)
  } catch (e) {
    stderr.write(`puppeteer: push refused — cannot list the commits to check them for AI traces (${excerpt(e.message)})\n`)
    return 1
  }
  if (traced.length === 0) return 0
  const items = traced.map((c) => {
    const others = c.hits.length > 1 ? ` (+${c.hits.length - 1} more)` : ''
    return `  ${c.sha.slice(0, 10)} ${excerpt(c.subject, 72)}: ${excerpt(c.hits[0])}${others}`
  })
  stderr.write(
    cappedLines(
      `puppeteer: push refused — ${traced.length} commit(s) not on any remote yet carry AI traces. ` +
        'Remove those lines from these commits only (`git commit --amend` for the last one, ' +
        '`git rebase -i` with reword for older ones), then push again:',
      items,
    ),
  )
  return 1
}

function runGit(args) {
  return execFileSync('git', args, {
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
  })
}

/**
 * @param {string[]} argv `<hook> <hook args…>`
 * @param {{stderr?: {write: (s: string) => unknown}, readStdin?: () => string, git?: (args: string[]) => string}} [io]
 */
export function main(argv, io = {}) {
  const stderr = io.stderr ?? process.stderr
  const [hook, ...args] = argv
  if (hook === 'prepare-commit-msg' || hook === 'commit-msg') return cleanMessageFile(args[0], stderr)
  if (hook === 'pre-push') {
    const input = (io.readStdin ?? (() => fs.readFileSync(0, 'utf8')))()
    return checkPush(input, io.git ?? runGit, stderr)
  }
  return 0
}

function isEntry() {
  try {
    return fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))
  } catch {
    return false
  }
}

if (process.argv[1] && isEntry()) process.exitCode = main(process.argv.slice(2))
