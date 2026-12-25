// Removing a repo from the project screen: it goes to the Trash with no confirm, the list
// reloads, and the "Moved to the Trash · Undo" toast brings it back. Pure, so the order is
// tested without a component (__tests__/repoTrash.test.mjs).

export interface RepoTrashDeps {
  /** Moves the repo to the Trash (`remove_repo`). */
  remove: (id: string) => Promise<unknown>
  /** Takes it out of the Trash (`restore_item`). */
  restore: (id: string) => Promise<unknown>
  /** Reloads the project's repo list. */
  reload: () => Promise<unknown>
  movedToTrash: (name: string, undo: () => Promise<unknown>) => void
}

/** Moves `repo` to the Trash and shows the toast whose Undo restores it; a failed move throws. */
export async function trashRepo(deps: RepoTrashDeps, repo: { id: string; name: string }): Promise<void> {
  await deps.remove(repo.id)
  await deps.reload()
  deps.movedToTrash(repo.name, async () => {
    await deps.restore(repo.id)
    await deps.reload()
  })
}
