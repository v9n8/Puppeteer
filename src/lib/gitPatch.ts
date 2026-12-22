// Git sources of the Changed files tab: the payloads of `project_git_info`,
// `project_git_log` and `project_git_diff`, the unified-diff parser that splits
// the one capped patch into files / hunks / lines, and find in diff. Pure (no
// Vue, no `@/` imports) so `node --test` loads it.

export type GitFileStatus = 'added' | 'modified' | 'deleted' | 'renamed' | 'copied' | 'type_changed'

export interface GitChangedFile {
  path: string
  old_path: string | null
  status: GitFileStatus
  /** null for a binary file. */
  added: number | null
  deleted: number | null
}

export interface GitDiff {
  files: GitChangedFile[]
  patch: string
  /** `patch` was cut at 1 MiB; `files` is still complete. */
  truncated: boolean
  base: string | null
}

export interface GitInfo {
  top: string
  has_head: boolean
  current_branch: string | null
  default_base: string | null
  branches: string[]
}

export interface GitCommit {
  sha: string
  short: string
  author: string
  /** Unix seconds. */
  time: number
  subject: string
}

export type GitDiffSource =
  | { kind: 'uncommitted' }
  | { kind: 'branch'; base: string | null }
  | { kind: 'commit'; sha: string }

/** What the Changed files tab compares: the Session's own edits, or a git source. */
export type ChangedSource = 'session' | 'uncommitted' | 'branch' | 'commit'

/** The `project_git_diff` request of `source`; null when it cannot run yet (no base branch, no commit chosen). */
export function gitRequest(source: ChangedSource, base: string | null, defaultBase: string | null, sha: string | null): GitDiffSource | null {
  switch (source) {
    case 'uncommitted':
      return { kind: 'uncommitted' }
    case 'branch': {
      const b = base ?? defaultBase
      return b ? { kind: 'branch', base: b } : null
    }
    case 'commit':
      return sha ? { kind: 'commit', sha } : null
    default:
      return null
  }
}

/** The commit to keep shown after the list (re)loads: the chosen one while it is still listed, else the newest. */
export function pickSha(list: GitCommit[], current: string | null): string | null {
  return list.some((c) => c.sha === current) ? current : list[0]?.sha ?? null
}

/** One row of a hunk. `note` is git's "\ No newline at end of file". */
export interface PatchLine {
  kind: 'add' | 'del' | 'ctx' | 'note'
  text: string
  oldNo?: number
  newNo?: number
}

export interface PatchHunk {
  header: string
  lines: PatchLine[]
}

export interface PatchFile {
  /** Path after the change (before it, for a deleted file), relative to the repository. */
  path: string
  /** Path before a rename or copy. */
  oldPath: string | null
  isNew: boolean
  isDeleted: boolean
  isRename: boolean
  binary: boolean
  hunks: PatchHunk[]
}

const C_ESCAPES: Record<string, number> = { a: 7, b: 8, t: 9, n: 10, v: 11, f: 12, r: 13, '"': 34, '\\': 92 }

/** A path git quoted C-style (`"a/caf\303\251.txt"`): escapes and octal UTF-8 bytes decoded. */
function unquote(s: string): string {
  if (!(s.length >= 2 && s.startsWith('"') && s.endsWith('"'))) return s
  const bytes: number[] = []
  const body = s.slice(1, -1)
  for (let i = 0; i < body.length; i++) {
    const c = body[i]
    if (c !== '\\') {
      bytes.push(...new TextEncoder().encode(c))
      continue
    }
    const next = body[i + 1] ?? ''
    const octal = /^[0-7]{3}/.exec(body.slice(i + 1, i + 4))
    if (octal) {
      bytes.push(parseInt(octal[0], 8))
      i += 3
    } else {
      bytes.push(C_ESCAPES[next] ?? next.charCodeAt(0))
      i += 1
    }
  }
  return new TextDecoder().decode(new Uint8Array(bytes))
}

/** A `---` / `+++` name: unquoted, without its `a/` / `b/` prefix and the tab git adds after a name with a space. null for /dev/null. */
function headerName(raw: string): string | null {
  const name = unquote(raw.replace(/\t$/, ''))
  if (name === '/dev/null') return null
  return name.replace(/^[ab]\//, '')
}

/** The `b/` path of a `diff --git a/X b/Y` line, for sections with no `---` / `+++` (mode change, binary, pure rename). */
function pathFromDiffLine(rest: string): string {
  if (rest.startsWith('"')) {
    const m = /^"(?:[^"\\]|\\.)*" (.+)$/.exec(rest)
    if (m) return headerName(m[1]) ?? ''
  }
  // Unquoted: "a/X b/X" with both halves the same, so a space in X is not a separator.
  const half = (rest.length - 1) / 2
  if (Number.isInteger(half) && rest[half] === ' ' && rest.slice(2, half) === rest.slice(half + 3)) {
    return rest.slice(half + 3)
  }
  const cut = rest.lastIndexOf(' b/')
  return cut >= 0 ? rest.slice(cut + 3) : rest
}

const HUNK_HEADER = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/

/** Split a `git diff --patch` text into files. A patch cut short keeps the lines it has. */
export function parsePatch(patch: string): PatchFile[] {
  const files: PatchFile[] = []
  let file: PatchFile | null = null
  let hunk: PatchHunk | null = null
  let oldNo = 0
  let newNo = 0
  // Lines still due in the current hunk: until both reach 0, "+++ x" or "--- x" is content, not a header.
  let oldLeft = 0
  let newLeft = 0
  const rows = patch.split('\n')
  if (rows[rows.length - 1] === '') rows.pop()
  for (const row of rows) {
    const line = row.endsWith('\r') ? row.slice(0, -1) : row
    if (hunk && (oldLeft > 0 || newLeft > 0 || line.startsWith('\\'))) {
      const c = line[0] ?? ' '
      const text = line.slice(1)
      if (c === '+') {
        hunk.lines.push({ kind: 'add', text, newNo: newNo++ })
        newLeft--
        continue
      }
      if (c === '-') {
        hunk.lines.push({ kind: 'del', text, oldNo: oldNo++ })
        oldLeft--
        continue
      }
      if (c === ' ') {
        hunk.lines.push({ kind: 'ctx', text, oldNo: oldNo++, newNo: newNo++ })
        oldLeft--
        newLeft--
        continue
      }
      if (c === '\\') {
        hunk.lines.push({ kind: 'note', text: line.replace(/^\\\s?/, '') })
        continue
      }
    }
    if (line.startsWith('diff --git ')) {
      hunk = null
      file = { path: pathFromDiffLine(line.slice('diff --git '.length)), oldPath: null, isNew: false, isDeleted: false, isRename: false, binary: false, hunks: [] }
      files.push(file)
      continue
    }
    if (!file) continue
    const h = HUNK_HEADER.exec(line)
    if (h) {
      oldNo = Number(h[1])
      newNo = Number(h[3])
      oldLeft = h[2] === undefined ? 1 : Number(h[2])
      newLeft = h[4] === undefined ? 1 : Number(h[4])
      hunk = { header: line, lines: [] }
      file.hunks.push(hunk)
      continue
    }
    if (hunk) continue
    if (line.startsWith('new file mode')) file.isNew = true
    else if (line.startsWith('deleted file mode')) file.isDeleted = true
    else if (line.startsWith('rename from ')) {
      file.isRename = true
      file.oldPath = unquote(line.slice('rename from '.length))
    } else if (line.startsWith('rename to ')) file.path = unquote(line.slice('rename to '.length))
    else if (line.startsWith('copy from ')) file.oldPath = unquote(line.slice('copy from '.length))
    else if (line.startsWith('copy to ')) file.path = unquote(line.slice('copy to '.length))
    else if (line.startsWith('Binary files ') || line === 'GIT binary patch') file.binary = true
    else if (line.startsWith('+++ ')) {
      const name = headerName(line.slice(4))
      if (name !== null) file.path = name
    } else if (line.startsWith('--- ') && file.isDeleted) {
      const name = headerName(line.slice(4))
      if (name !== null) file.path = name
    }
  }
  return files
}

/**
 * The files to list for `query`: a case-insensitive path match, or a file in
 * `withHits` (its content matches). An empty query keeps every file.
 */
export function filterFiles(files: GitChangedFile[], query: string, withHits: ReadonlySet<string> = new Set()): GitChangedFile[] {
  const q = query.trim().toLowerCase()
  if (!q) return files
  return files.filter((f) => f.path.toLowerCase().includes(q) || withHits.has(f.path))
}

export interface FindHit {
  path: string
  hunk: number
  line: number
}

/** Every line of `files` whose text holds `query` (case-insensitive): file-list order, then hunk / line order. */
export function findHits(files: GitChangedFile[], parsed: ReadonlyMap<string, PatchFile>, query: string): FindHit[] {
  const q = query.trim().toLowerCase()
  if (!q) return []
  const hits: FindHit[] = []
  for (const f of files) {
    const p = parsed.get(f.path)
    if (!p) continue
    p.hunks.forEach((h, hi) => {
      h.lines.forEach((l, li) => {
        if (l.kind !== 'note' && l.text.toLowerCase().includes(q)) hits.push({ path: f.path, hunk: hi, line: li })
      })
    })
  }
  return hits
}

/** The next (`dir` 1) or previous (-1) of `n` hits from `i`, wrapping; -1 when there is none. */
export function stepHit(i: number, n: number, dir: 1 | -1): number {
  if (n <= 0) return -1
  if (i < 0 || i >= n) return dir === 1 ? 0 : n - 1
  return (i + dir + n) % n
}

const STATUS_KEYS: Record<GitFileStatus, string> = {
  added: 'run.changedFiles.statusAdded',
  modified: 'run.changedFiles.statusModified',
  deleted: 'run.changedFiles.statusDeleted',
  renamed: 'run.changedFiles.statusRenamed',
  copied: 'run.changedFiles.statusCopied',
  type_changed: 'run.changedFiles.statusTypeChanged',
}

/** i18n key of a file's status badge; a binary file (no counts) shows "binary". */
export function statusKey(f: GitChangedFile): string {
  if (f.added === null && f.deleted === null) return 'run.changedFiles.binary'
  return STATUS_KEYS[f.status]
}
