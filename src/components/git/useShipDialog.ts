// The commit dialog's app-wide state (one dialog, mounted once in App.vue):
// which Session it is open for, and which Sessions are known to be in a git
// repository (the Session menu offers "Commit…" only for those). The
// `git_ship_*` calls live here, typed, so the dialog only drives its stages.
import { reactive, ref } from 'vue'
import { invoke } from '@/lib/tauri'
import type { CommitResult, PrDraft, PrResult, PushResult, ShipInfo } from '@/lib/gitShip'

const runId = ref<string | null>(null)
/** Sessions whose folder is (true) or is not (false) in a git work tree. */
const gitRuns = reactive(new Map<string, boolean>())
const probing = new Set<string>()

/** Open the dialog for a Session (Changed files header, Session menu). */
export function openShipDialog(id: string) {
  runId.value = id
}

export function closeShipDialog() {
  runId.value = null
}

/** Whether the Session's folder is known to be a git repository. */
export function isGitRun(id: string): boolean {
  return gitRuns.get(id) === true
}

/** Ask once per Session whether its folder is a git repository (cheap: no diff). */
export function probeGitRun(id: string) {
  if (!id || gitRuns.has(id) || probing.has(id)) return
  probing.add(id)
  invoke<unknown>('project_git_info', { runId: id })
    .then((info) => gitRuns.set(id, !!info))
    .catch(() => gitRuns.set(id, false))
    .finally(() => probing.delete(id))
}

/** What the Changed files tab already learned about the Session. */
export function rememberGitRun(id: string, isGit: boolean) {
  if (id) gitRuns.set(id, isGit)
}

export const shipApi = {
  info: (id: string) => invoke<ShipInfo | null>('git_ship_info', { runId: id }),
  draftMessage: (id: string, paths: string[]) => invoke<string>('git_ship_draft_message', { runId: id, paths }),
  commit: (id: string, paths: string[], message: string) => invoke<CommitResult>('git_ship_commit', { runId: id, paths, message }),
  createBranch: (id: string, name: string) => invoke<void>('git_ship_create_branch', { runId: id, name }),
  push: (id: string, remote: string, accountId: string | null, allowDefaultBranch: boolean) =>
    invoke<PushResult>('git_ship_push', { runId: id, remote, accountId, allowDefaultBranch }),
  draftPr: (id: string, remote: string) => invoke<PrDraft>('git_ship_draft_pr', { runId: id, remote }),
  createPr: (id: string, remote: string, accountId: string, title: string, body: string, base: string) =>
    invoke<PrResult>('git_ship_create_pr', { runId: id, remote, accountId, title, body, base }),
}

export function useShipDialog() {
  return { runId, close: closeShipDialog }
}
