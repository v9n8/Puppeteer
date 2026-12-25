// The Undo of a note delete: deleted notes are in the Trash, so undoing restores them.

import { TRASH_COMMANDS, type Invoke } from './trashKinds.ts'

/** Takes the notes `ids` back out of the Trash; a refused restore rejects. */
export async function restoreNotes(invoke: Invoke, ids: readonly string[]): Promise<void> {
  await Promise.all(ids.map((id) => invoke(TRASH_COMMANDS.restore, { kind: 'note', id })))
}
