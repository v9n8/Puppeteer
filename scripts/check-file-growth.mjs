#!/usr/bin/env node
/**
 * Fail when a source or locale file that is over the size cap still grows.
 *
 * Why this exists: the agent's file-reading tool stops near 48 KB, so a file
 * past that size can no longer be read whole and every edit to it gets riskier.
 * Files already over the cap may receive small bridging lines (an import, a
 * registration, a call into a new module), so up to GROWTH_SLACK bytes of
 * growth is allowed; anything bigger belongs in a new module beside the file.
 * A file moved to a new name keeps its old size as the base: a rename, or a
 * copy whose source was cut down to a shim (an entry that must keep its name
 * and now only imports the moved code). One source backs one copy; any other
 * copy, and a copy whose source stays or is gone, is new code.
 *
 * Two rules, both per file over the cap:
 * 1. Growth since the base commit stays within GROWTH_SLACK. The base is
 *    BASE_SHA (set by CI), else the merge-base with origin/main, else with
 *    main; on main itself (base == HEAD) the last commit is checked.
 * 2. A file listed in scripts/file-size-baseline.json never ends above
 *    baseline + GROWTH_SLACK, however many commits it took to get there. Rule 1
 *    alone moves its base with every push, so small steps would add up.
 * The baseline only shrinks: lower it with --update after splitting a file,
 * never raise it to make a build pass. A moved file takes its key with it
 * (edit the JSON key, do not run --update first: that drops the old key).
 * Uncommitted and untracked files count too.
 *
 * It never blocks a build it cannot judge: no git, a shallow clone (the CI
 * frontend job and release builds) or no base found → a notice and exit 0.
 *
 * Usage: pnpm check:size
 *        node scripts/check-file-growth.mjs --update   (lower the baseline; needs no base commit)
 */
import { execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

export const SIZE_CAP = 48_000
export const GROWTH_SLACK = 256
// Largest source left behind by a move: an entry with a comment and an import.
export const SHIM_MAX = 1_024
const BASELINE_FILE = 'scripts/file-size-baseline.json'

const SCOPE_DIRS = /^(src\/|src-tauri\/src\/|sidecar[^/]*\/|relay\/|remote-e2e\/|scripts\/)/
const SCOPE_EXTS = /\.(rs|ts|vue|mjs|js)$/
// Migrations are append-only history; vendored deps are not ours to split.
const EXCLUDED = /(^|\/)(migrations|node_modules)\//
// Locale JSON is hand-edited like source and was the first JSON past the cap.
// Other JSON (lockfiles, fixtures, release history, config) is generated,
// recorded or tiny, so it stays out.
const LOCALE_JSON = /^src\/i18n\/locales\/.+\.json$/

/** Whether a repo-relative path is a locale string file (src/i18n/locales/<lang>/<ns>.json). */
export function isLocaleJson(path) {
  return LOCALE_JSON.test(path)
}

/** Whether a repo-relative path is a file this gate looks at. */
export function inScope(path) {
  if (EXCLUDED.test(path)) return false
  return isLocaleJson(path) || (SCOPE_DIRS.test(path) && SCOPE_EXTS.test(path))
}

/**
 * Blocked when the file ends over the cap and grew more than the slack. A file
 * crossing the cap for the first time is judged the same way, so it is blocked
 * unless the crossing step itself is within the slack. With a `baseline` (its
 * fixed size from the baseline file) it is also blocked past baseline + slack;
 * `overBaseline` tells which rule did it.
 */
export function verdict({ before, after, baseline }) {
  const over = after > SIZE_CAP
  const overBaseline = over && baseline !== undefined && after > baseline + GROWTH_SLACK
  return { blocked: over && (after - before > GROWTH_SLACK || overBaseline), overBaseline }
}

/** A byte delta with its sign, so a file that shrank but is still past its baseline does not read "+-1000". */
const signed = (n) => (n >= 0 ? `+${n}` : `${n}`)

const keyOf = (files, path) => (path && Object.hasOwn(files, path) ? files[path] : undefined)

const sortedByPath = (files) => Object.fromEntries(Object.entries(files).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))

/** The baseline file's text for `files` (path → bytes): sorted keys, LF, trailing newline. */
export function formatBaseline(files) {
  return JSON.stringify({ version: 1, files: sortedByPath(files) }, null, 2) + '\n'
}

/** The baseline's `files` (path → bytes); null when the file does not exist; throws on a file that cannot be used. */
export function readBaseline(root) {
  let text
  try {
    text = readFileSync(join(root, BASELINE_FILE), 'utf8')
  } catch (err) {
    if (err.code === 'ENOENT') return null
    throw err
  }
  const data = JSON.parse(text)
  if (data?.version !== 1) throw new Error('version must be 1')
  const files = data.files
  if (files === null || typeof files !== 'object' || Array.isArray(files)) throw new Error('"files" must be an object')
  for (const [path, size] of Object.entries(files)) {
    if (!Number.isInteger(size) || size <= 0) throw new Error(`${path}: size must be a positive integer`)
  }
  return files
}

/**
 * The baseline after --update: a key whose file is gone or no longer over the
 * cap is dropped, any other is lowered to the file's size, never raised. Keys
 * are never added, except when there is no baseline yet (`old` null): then
 * every in-scope file of `paths` over the cap gets one. Sizes: `sizeNow(path)`.
 * Returns `{ files, changes }`, `changes` being one line each.
 */
export function updateBaseline(old, paths, sizeNow) {
  const files = {}
  const changes = []
  if (old === null) {
    for (const path of paths) {
      const size = inScope(path) ? sizeNow(path) : null
      if (size !== null && size > SIZE_CAP) {
        files[path] = size
        changes.push(`added ${path} ${size} B`)
      }
    }
    return { files: sortedByPath(files), changes }
  }
  for (const [path, was] of Object.entries(old)) {
    const size = sizeNow(path)
    if (size === null || size <= SIZE_CAP) {
      changes.push(`removed ${path} (${size === null ? 'file is gone' : `${size} B, not over ${SIZE_CAP} B`})`)
    } else if (size < was) {
      files[path] = size
      changes.push(`lowered ${path} ${was} → ${size} B`)
    } else {
      files[path] = was
    }
  }
  return { files: sortedByPath(files), changes }
}

/**
 * Byte size of file content with each CRLF counted as one byte. Sources are
 * stored with LF, but a Windows checkout (core.autocrlf=true, no
 * .gitattributes) writes CRLF, so the raw size on disk would read as one
 * byte of growth per line against the blob size.
 */
export function storedSize(buf) {
  let crlf = 0
  for (let i = buf.indexOf(13); i !== -1; i = buf.indexOf(13, i + 1)) {
    if (buf[i + 1] === 10) crlf++
  }
  return buf.length - crlf
}

function git(args, cwd) {
  try {
    return execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
  } catch {
    return null
  }
}

const isCommit = (rev, cwd) => rev && git(['cat-file', '-e', `${rev}^{commit}`], cwd) !== null

export function findBase(root) {
  const head = git(['rev-parse', 'HEAD'], root)?.trim()
  if (!head) return null
  let base = isCommit(process.env.BASE_SHA, root) ? process.env.BASE_SHA : null
  for (const ref of ['origin/main', 'main']) {
    if (base) break
    base = git(['merge-base', 'HEAD', ref], root)?.trim() || null
  }
  if (!base) return null
  base = git(['rev-parse', base], root)?.trim() ?? base
  if (base === head && git(['branch', '--show-current'], root)?.trim() === 'main') {
    return git(['rev-parse', 'HEAD~1'], root)?.trim() || null
  }
  return base
}

/**
 * `[{ path, oldPath, copied, score }]` for files added, modified, renamed or
 * copied since base, plus untracked ones, kept by `keep` (this gate's scope
 * unless a caller passes its own). `copied`: git found `path` as a copy of
 * `oldPath`; `score`: git's similarity for a rename or copy (0-100).
 */
export function changedFiles(root, base, keep = inScope) {
  // -l0: past diff.renameLimit git silently drops inexact detection, and -C
  // raises the count enough for a wide range (~2 000 files) to get there.
  const out = git(['diff', '-z', '--name-status', '-M', '-C', '-l0', '--diff-filter=AMRC', base], root) ?? ''
  const parts = out.split('\0').filter(Boolean)
  const files = []
  for (let i = 0; i < parts.length; ) {
    const status = parts[i++]
    if (status.startsWith('R') || status.startsWith('C')) {
      const oldPath = parts[i++]
      files.push({ path: parts[i++], oldPath, copied: status.startsWith('C'), score: Number(status.slice(1)) })
    } else {
      const path = parts[i++]
      files.push({ path, oldPath: path })
    }
  }
  const untracked = git(['ls-files', '-z', '--others', '--exclude-standard'], root) ?? ''
  for (const path of untracked.split('\0').filter(Boolean)) files.push({ path, oldPath: null })
  return files.filter((f) => keep(f.path))
}

/**
 * The base path each changed file is measured against (`from`; null = a new
 * file) and, for a copy that is not a move, `why`. A rename keeps its old
 * path. A copy keeps it only when the source is still there, cut down to a
 * shim, and it is the source's best copy: one moved body has one new home.
 * Best = highest git score, then biggest, then first path, so renaming a
 * file never changes which copy that is.
 * `sizeNow(path)`: the file's size now, null when it is gone.
 */
export function measureFrom(files, sizeNow) {
  const isShimNow = (path) => {
    const size = sizeNow(path)
    return size !== null && size <= SHIM_MAX
  }
  const best = new Map()
  const better = (a, b) => (a.score ?? 0) - (b.score ?? 0) || (sizeNow(a.path) ?? 0) - (sizeNow(b.path) ?? 0) || (a.path < b.path ? 1 : -1)
  for (const f of files) {
    if (!f.copied || !isShimNow(f.oldPath)) continue
    const held = best.get(f.oldPath)
    if (!held || better(f, held) > 0) best.set(f.oldPath, f)
  }
  return files.map((f) => {
    if (!f.copied) return { ...f, from: f.oldPath }
    if (!isShimNow(f.oldPath)) {
      return { ...f, from: null, why: `copy of ${f.oldPath}, which is gone or was not cut down to a shim (≤ ${SHIM_MAX} B)` }
    }
    if (best.get(f.oldPath) !== f) return { ...f, from: null, why: `another copy of ${f.oldPath}, whose old size counts for its closest copy only` }
    return { ...f, from: f.oldPath }
  })
}

/** Size of the file at `path` now, CRLF as LF; null when it cannot be read. */
function sizeNow(root, path) {
  try {
    return storedSize(readFileSync(join(root, path)))
  } catch {
    return null
  }
}

function sizeAt(root, base, path) {
  if (!path) return 0
  const size = git(['cat-file', '-s', `${base}:${path}`], root)
  return size === null ? 0 : Number(size.trim())
}

/** `--update`: rewrite the baseline file from the sizes now. Needs the git root only, no base commit. */
function update(root) {
  let old
  try {
    old = readBaseline(root)
  } catch (err) {
    console.error(`file-growth: cannot read ${BASELINE_FILE}: ${err.message}`)
    return 1
  }
  const tracked = old === null ? (git(['ls-files', '-z'], root) ?? '').split('\0').filter(Boolean) : []
  const { files, changes } = updateBaseline(old, tracked, (p) => sizeNow(root, p))
  if (changes.length > 0 || old === null) {
    mkdirSync(dirname(join(root, BASELINE_FILE)), { recursive: true })
    writeFileSync(join(root, BASELINE_FILE), formatBaseline(files))
  }
  console.log(changes.length > 0 ? changes.map((c) => `file-growth: ${c}`).join('\n') : 'file-growth: baseline already up to date')
  return 0
}

/** One line per baseline key that no longer matches its file. Informational: never changes the exit code. */
function staleNotes(root, baseline) {
  const notes = []
  for (const [path, was] of Object.entries(baseline)) {
    const now = sizeNow(root, path)
    if (now !== null && now > SIZE_CAP && now >= was) continue
    notes.push(`file-growth: baseline lists ${path} at ${was} B, now ${now === null ? 'gone' : `${now} B`}; lower it with node scripts/check-file-growth.mjs --update`)
  }
  return notes
}

function main() {
  const root = git(['rev-parse', '--show-toplevel'])?.trim()
  if (process.argv.includes('--update')) {
    if (root) return update(root)
    console.error('file-growth: --update needs a git checkout')
    return 1
  }
  if (!root) {
    console.log('file-growth: not a git checkout, skipped')
    return 0
  }
  if (git(['rev-parse', '--is-shallow-repository'], root)?.trim() === 'true') {
    console.log('file-growth: shallow clone, skipped (the CI detect job runs it with full history)')
    return 0
  }
  const base = findBase(root)
  if (!base) {
    console.log('file-growth: no base commit found (BASE_SHA, origin/main, main), skipped')
    return 0
  }
  let baseline
  try {
    baseline = readBaseline(root) ?? {}
  } catch (err) {
    // A broken committed file must not silently switch the fixed cap off.
    console.error(`file-growth: cannot read ${BASELINE_FILE}: ${err.message}`)
    return 1
  }

  const files = changedFiles(root, base)
  const blocked = []
  for (const { path, from, why } of measureFrom(files, (p) => sizeNow(root, p))) {
    const after = sizeNow(root, path)
    if (after === null) continue // listed by git but gone from disk: nothing to measure
    const before = sizeAt(root, base, from)
    // A moved file that is still over the cap must take its baseline key along.
    if (from && from !== path && after > SIZE_CAP && keyOf(baseline, from) !== undefined && keyOf(baseline, path) === undefined) {
      blocked.push({ path, before, after, note: `baseline key of ${from} not moved to ${path}: move the key in ${BASELINE_FILE}` })
      continue
    }
    const limit = keyOf(baseline, path) ?? keyOf(baseline, from)
    const v = verdict({ before, after, baseline: limit })
    if (v.blocked) blocked.push({ path, before, after, why, limit: v.overBaseline ? `baseline ${limit} B + ${GROWTH_SLACK} B = ${limit + GROWTH_SLACK} B` : undefined })
  }
  const notes = staleNotes(root, baseline)

  const short = base.slice(0, 8)
  if (blocked.length === 0) {
    console.log(`file-growth: ${files.length} changed files checked against ${short}, none over ${SIZE_CAP} B grew more than ${GROWTH_SLACK} B or went past its baseline`)
    for (const note of notes) console.log(note)
    return 0
  }
  console.error(`file-growth: ${blocked.length} files over ${SIZE_CAP} B grew more than ${GROWTH_SLACK} B since ${short} or went past their baseline\n`)
  for (const { path, before, after, why, limit, note } of blocked) {
    console.error(`  ${path}: ${before} B → ${after} B (${signed(after - before)} B)${limit ? `; ${limit}` : ''}${note ? `\n    ${note}` : ''}${why ? `\n    measured as new: ${why}` : ''}`)
    // An annotation shows the reason in the PR checks, where the skipped test jobs hide it.
    if (process.env.GITHUB_ACTIONS === 'true') {
      const file = path.replace(/[%\r\n:,]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, '0')}`)
      const fix = isLocaleJson(path) ? 'move new strings to a new locale file beside it' : 'move new code to a module beside it'
      console.log(`::error file=${file}::${before} B → ${after} B (${signed(after - before)} B); over ${SIZE_CAP} B, ${fix}${limit ? `; ${limit}` : ''}${note ? `; ${note}` : ''}${why ? `; measured as new: ${why}` : ''}`)
    }
  }
  if (blocked.some((f) => !isLocaleJson(f.path))) {
    console.error('\n  hint: put the new code in a new module beside the file and keep only a small bridging change here')
  }
  if (blocked.some((f) => isLocaleJson(f.path))) {
    console.error('\n  hint: for locale JSON, put the new strings in a new namespace file under src/i18n/locales/<lang>/ (en and vi) and use that namespace')
  }
  for (const note of notes) console.log(note)
  return 1
}

// Run only as a CLI, so the unit test can import verdict() without side effects.
// realpath on both sides: import.meta.url is already resolved, argv[1] may not be.
if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exit(main())
}
