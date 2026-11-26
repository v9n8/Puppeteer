// Merge / diff of a conductor worker's branch from its result card (CA-47). The
// backend (src-tauri/src/conductor/worktree.rs) computes the diff and runs the
// merge; this file decides when the buttons are off and turns its answers into
// text. Kept free of Vue / DOM / `@/` imports so it can be unit-tested with `node --test`.

/** One changed file of {@link WorkerDiff}; `added` / `deleted` are null for a binary file. */
export interface WorkerDiffFile {
  path: string
  added: number | null
  deleted: number | null
}

/** `conductor_worker_diff`: what merging the worker would bring into the project. */
export interface WorkerDiff {
  branch: string
  /** The commit the worker's branch left the project's current branch at. */
  base: string
  files: WorkerDiffFile[]
  patch: string
  /** `patch` was cut at 1 MiB; `files` is always complete. */
  truncated: boolean
}

/** `conductor_worker_merge`: a conflict leaves the project as it was. */
export type MergeOutcome =
  | { status: 'merged'; commit: string; rescued: boolean }
  | { status: 'conflict'; files: string[] }

/** vue-i18n's `t`; `plural` picks the form of a `one | many` message. */
type Translate = (key: string, params?: Record<string, unknown>, plural?: number) => string

export interface WorkerMergeState {
  disabled: boolean
  /** i18n key of the tooltip saying why the buttons are off; null when on. */
  reasonKey: string | null
}

/**
 * Whether the card's "View diff" / "Merge" buttons are on. `run` is the worker's
 * run record (undefined until the run list has it): without a known worktree the
 * worker worked in the project folder and has no branch to merge. `status` is the
 * worker's live status; the backend refuses a merge mid-turn as well.
 */
export function workerMergeState(
  run: { worktree_path?: string | null } | undefined,
  status: string,
  trashed: boolean,
): WorkerMergeState {
  if (trashed) return { disabled: true, reasonKey: 'conductor.result.inTrash' }
  if (status === 'running') return { disabled: true, reasonKey: 'conductor.merge.running' }
  if (!run?.worktree_path) return { disabled: true, reasonKey: 'conductor.merge.noWorktree' }
  return { disabled: false, reasonKey: null }
}

/** Conflicting files a toast lists by name; the rest are counted. */
const MAX_LISTED_FILES = 8

/** The toast after a merge: the new commit, or the files in conflict. */
export function mergeOutcomeMessage(
  o: MergeOutcome,
  t: Translate,
): { variant: 'success' | 'error'; text: string } {
  if (o.status === 'merged') {
    const text = t('conductor.merge.merged', { commit: o.commit.slice(0, 7) })
    return { variant: 'success', text: o.rescued ? `${text} ${t('conductor.merge.rescued')}` : text }
  }
  const listed = o.files.slice(0, MAX_LISTED_FILES)
  const rest = o.files.length - listed.length
  if (rest > 0) listed.push(t('conductor.merge.moreFiles', { n: rest }))
  return { variant: 'error', text: t('conductor.merge.conflict', { files: listed.join(', ') }) }
}

/** The warning above a cut patch; empty when the patch is whole. */
export function diffWarning(d: WorkerDiff, t: Translate): string {
  return d.truncated ? t('conductor.merge.truncated') : ''
}

/** "+3 −1" for a file, "-" for a binary one. */
export function diffFileStat(f: WorkerDiffFile): string {
  if (f.added === null || f.deleted === null) return '-'
  return `+${f.added} −${f.deleted}`
}

/** Files, and lines added / deleted over the text files. */
export function diffTotals(d: WorkerDiff): { files: number; added: number; deleted: number } {
  return {
    files: d.files.length,
    added: d.files.reduce((n, f) => n + (f.added ?? 0), 0),
    deleted: d.files.reduce((n, f) => n + (f.deleted ?? 0), 0),
  }
}

/** The confirm dialog's text: which branch goes where, and how much it brings. */
export function mergeConfirmMessage(d: WorkerDiff, t: Translate): string {
  const { files: n, added, deleted } = diffTotals(d)
  const files = t('conductor.merge.fileCount', { n }, n)
  return t('conductor.merge.confirmMessage', { branch: d.branch, files, added, deleted })
}

export type PatchLineKind = 'meta' | 'hunk' | 'add' | 'del' | 'ctx'

export interface PatchChunk {
  kind: PatchLineKind
  /** The lines of the chunk, joined by `\n`. */
  text: string
}

/**
 * The patch as runs of lines of one kind, so the dialog tints them with a few
 * elements instead of one per line (a patch can be 1 MiB). A file's header
 * (`diff --git` up to its first `@@`) is `meta`, so its `--- a/…` / `+++ b/…`
 * are not taken for removed / added lines.
 */
export function patchChunks(patch: string): PatchChunk[] {
  const chunks: PatchChunk[] = []
  let lines: string[] = []
  let kind: PatchLineKind | null = null
  let inHeader = false
  const flush = () => {
    if (kind && lines.length) chunks.push({ kind, text: lines.join('\n') })
    lines = []
  }
  const body = patch.endsWith('\n') ? patch.slice(0, -1) : patch
  if (!body) return chunks
  for (const line of body.split('\n')) {
    let k: PatchLineKind
    if (line.startsWith('diff --git ')) {
      inHeader = true
      k = 'meta'
    } else if (line.startsWith('@@')) {
      inHeader = false
      k = 'hunk'
    } else if (inHeader) k = 'meta'
    else if (line.startsWith('+')) k = 'add'
    else if (line.startsWith('-')) k = 'del'
    else k = 'ctx'
    if (k !== kind) {
      flush()
      kind = k
    }
    lines.push(line)
  }
  flush()
  return chunks
}
