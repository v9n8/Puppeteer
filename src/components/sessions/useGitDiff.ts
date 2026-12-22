// Git sources of the Changed files tab: the source picker's value, the run's
// repository (none = only "Session turns" is offered), the commit list, and the
// diff of the chosen source parsed once into files. One instance per tab;
// returned as a reactive object so the header and the pane share it. The source
// always starts on "Session turns" and is not remembered.
import { reactive, ref, shallowRef, watch, type Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { gitRequest, parsePatch, pickSha, type ChangedSource, type GitCommit, type GitDiff, type GitInfo, type PatchFile } from '@/lib/gitPatch'

export type { ChangedSource }

export function useGitDiff(runId: Ref<string>) {
  const { t } = useI18n()
  const source = ref<ChangedSource>('session')
  /** null: the run's folder is not in a git work tree (or git is missing). */
  const info = shallowRef<GitInfo | null>(null)
  const commits = shallowRef<GitCommit[]>([])
  /** Base branch of the Branch source; null = the repository's default. */
  const base = ref<string | null>(null)
  /** Commit of the Commit source; null until the list has loaded. */
  const sha = ref<string | null>(null)
  const diff = shallowRef<GitDiff | null>(null)
  const parsed = shallowRef<ReadonlyMap<string, PatchFile>>(new Map())
  const loading = ref(false)
  const error = ref<string | null>(null)
  /** Why the repository could not be read (timeout, git failure); null when it was, or is not a repository. */
  const infoError = ref<string | null>(null)
  // Drops an answer that comes back after the run or the source changed.
  let seq = 0

  async function loadInfo(id: string) {
    try {
      const got = await invoke<GitInfo | null>('project_git_info', { runId: id })
      if (id !== runId.value) return
      info.value = got
      infoError.value = null
    } catch (e) {
      // Not a folder outside git (that answers null): a timeout or a git failure, shown with Retry.
      if (id !== runId.value) return
      info.value = null
      infoError.value = errorText(e, t)
    }
  }

  async function loadCommits() {
    const id = runId.value
    if (!id) return
    try {
      const list = await invoke<GitCommit[]>('project_git_log', { runId: id, limit: 50 })
      if (id !== runId.value) return
      commits.value = list
      sha.value = pickSha(list, sha.value)
    } catch (e) {
      if (id === runId.value) error.value = errorText(e, t)
    }
  }

  /** Run the diff of the current git source. */
  async function runDiff() {
    const id = runId.value
    if (!id || source.value === 'session') return
    if (source.value === 'commit' && !commits.value.length) {
      const before = sha.value
      await loadCommits()
      // A newly picked commit re-runs this through the watcher.
      if (sha.value !== before) return
    }
    const req = gitRequest(source.value, base.value, info.value?.default_base ?? null, sha.value)
    const my = ++seq
    if (!req) {
      diff.value = null
      parsed.value = new Map()
      return
    }
    loading.value = true
    error.value = null
    try {
      const got = await invoke<GitDiff>('project_git_diff', { runId: id, source: req })
      if (my !== seq) return
      diff.value = got
      parsed.value = new Map(parsePatch(got.patch).map((f) => [f.path, f]))
    } catch (e) {
      if (my !== seq) return
      error.value = errorText(e, t)
    } finally {
      if (my === seq) loading.value = false
    }
  }

  /**
   * The header's Reload: the repository (branches, first commit) and the commit
   * list too, since the agent may have committed or switched branch meanwhile.
   */
  async function reload() {
    const id = runId.value
    if (!id) return
    await loadInfo(id)
    if (source.value === 'session' || id !== runId.value) return
    if (source.value === 'commit') {
      const before = sha.value
      await loadCommits()
      // A newly picked commit re-runs the diff through the watcher.
      if (sha.value !== before) return
    }
    await runDiff()
  }

  watch(runId, (id) => {
    seq++
    source.value = 'session'
    info.value = null
    commits.value = []
    base.value = null
    sha.value = null
    diff.value = null
    parsed.value = new Map()
    loading.value = false
    error.value = null
    infoError.value = null
    if (id) void loadInfo(id)
  }, { immediate: true })

  watch([source, base, sha], ([s], [prev]) => {
    // A switch of source drops the other source's list, so it never shows under the wrong title.
    if (s !== prev) {
      diff.value = null
      parsed.value = new Map()
      error.value = null
    }
    void runDiff()
  })

  function setBase(name: string | null) { base.value = name }
  function setSha(value: string | null) { sha.value = value }

  return reactive({ source, info, commits, base, sha, diff, parsed, loading, error, infoError, reload, setBase, setSha })
}

export type GitDiffState = ReturnType<typeof useGitDiff>
