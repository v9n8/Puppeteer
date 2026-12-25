#!/usr/bin/env node
/**
 * Run eslint (never --fix) on the src/, scripts/, sidecar/, sidecar-codex/,
 * sidecar-mcp/ and sidecar-proxy/ files changed since a base commit. It is the
 * quick local check (`pnpm lint:changed`) and gives CI a short log of what a
 * change touched; CI also lints the whole tree with `pnpm lint:check`.
 *
 * The base and the changed files come from check-file-growth.mjs: BASE_SHA
 * (set by CI), else the merge-base with origin/main, else with main.
 * Uncommitted and untracked files count too; deleted files are left out.
 *
 * eslint runs through its Node API rather than `pnpm exec`: on Windows pnpm is
 * pnpm.cmd, which execFile cannot start without a shell.
 *
 * It never blocks a build it cannot judge: no git, a shallow clone or no base
 * found → a notice and exit 0.
 *
 * Usage: pnpm lint:changed
 */
import { execFileSync } from 'node:child_process'
import { existsSync, realpathSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { changedFiles, findBase } from './check-file-growth.mjs'

// The CI job lint-sidecar lints the sidecar* entries in full; a test keeps the two in step.
export const LINT_DIR_NAMES = ['src', 'scripts', 'sidecar', 'sidecar-codex', 'sidecar-mcp', 'sidecar-proxy']
const LINT_DIRS = new RegExp(`^(${LINT_DIR_NAMES.join('|')})/`)
const LINT_EXTS = /\.(vue|ts|tsx|mts|cts|js|mjs|cjs)$/
const EXCLUDED = /(^|\/)node_modules\//

/** Whether a repo-relative git path (always `/`-separated) is a file this gate lints. */
export function isLintTarget(path) {
  return LINT_DIRS.test(path) && LINT_EXTS.test(path) && !EXCLUDED.test(path)
}

function git(args, cwd) {
  try {
    return execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
  } catch {
    return null
  }
}

async function main() {
  const root = git(['rev-parse', '--show-toplevel'])?.trim()
  if (!root) {
    console.log('lint-changed: not a git checkout, skipped')
    return 0
  }
  if (git(['rev-parse', '--is-shallow-repository'], root)?.trim() === 'true') {
    console.log('lint-changed: shallow clone, skipped (no history to diff against)')
    return 0
  }
  const base = findBase(root)
  if (!base) {
    console.log('lint-changed: no base commit found (BASE_SHA, origin/main, main), skipped')
    return 0
  }

  const short = base.slice(0, 8)
  const paths = changedFiles(root, base, isLintTarget)
    .map((f) => f.path)
    .filter((p) => existsSync(resolve(root, p)))
  if (paths.length === 0) {
    console.log(`lint-changed: no changed files in ${LINT_DIR_NAMES.join(', ')} since ${short}, nothing to lint`)
    return 0
  }

  console.log(`lint-changed: linting ${paths.length} files changed since ${short}`)
  for (const p of paths) console.log(`  ${p}`)

  const { ESLint } = await import('eslint')
  const eslint = new ESLint({ cwd: root, warnIgnored: false })
  const results = await eslint.lintFiles(paths.map((p) => resolve(root, p)))
  const report = await (await eslint.loadFormatter('stylish')).format(results)
  if (report) console.log(report)
  // errorCount already includes fatal (parse) errors.
  const errors = results.reduce((n, r) => n + r.errorCount, 0)
  if (errors > 0) {
    console.error(`lint-changed: ${errors} eslint errors in changed files`)
    return 1
  }
  console.log('lint-changed: no eslint errors')
  return 0
}

// Run only as a CLI, so the unit test can import isLintTarget() without side effects.
if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exit(await main())
}
