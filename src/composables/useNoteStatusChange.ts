// Change one note's status from the Notes frame (a Kanban card dropped on another column),
// saved the same way as the panel's field row: a regular note through the notes store
// (`setFields`, which puts the old value back on failure), a secret note through
// `secretNoteSetFields` (no Reveal; the content never comes back). Toasts "Moved to …" or
// the error; the caller gets whether it was saved, to put the card back when not.
import type { Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit } from '@tauri-apps/api/event'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { ITEM_CHANGED } from '@/lib/itemWindow'
import { secretNoteSetFields, type SecretNoteMeta } from '@/lib/secretVault'
import { vaultError } from '@/lib/secretVaultCore'
import type { ListRow, StatusKey } from '@/lib/noteListView'
import { useNotesStore } from '@/stores/notes'

/** `secretNotes`: the host's list of secret notes (scopes Secret / All), updated in place once saved. */
export function useNoteStatusChange(secretNotes?: Ref<SecretNoteMeta[]>) {
  const { t } = useI18n()
  const { toast } = useToast()
  const notes = useNotesStore()

  async function saveRegular(id: string, status: ListRow['status']): Promise<string | null> {
    notes.error = null
    const ok = await notes.setFields(id, { status })
    const error = ok ? null : notes.error ?? ''
    notes.error = null
    // Tell the other webviews, as the panel does after a field change.
    if (ok) emit(ITEM_CHANGED, { kind: 'note' }).catch(() => {})
    return error
  }

  async function saveSecret(id: string, status: ListRow['status']): Promise<string | null> {
    if (!secretNotes) return ''
    try {
      const m = await secretNoteSetFields(id, { status })
      secretNotes.value = secretNotes.value.map((n) => (n.id === m.id ? m : n))
      return null
    } catch (e) {
      const { code, wait } = vaultError(e)
      return code ? t(`secretNotes.errors.${code}`, { n: wait ?? 0 }) : backendErrorText(e, t)
    }
  }

  /** true once saved; false (with an error toast) when not. */
  async function changeStatus(row: ListRow, to: StatusKey): Promise<boolean> {
    const status = to === 'none' ? null : to
    if (status === row.status) return true
    const error = row.kind === 'secret' ? await saveSecret(row.id, status) : await saveRegular(row.id, status)
    if (error !== null) {
      toast.error(t('noteFields.saveFailed', { error }))
      return false
    }
    toast.success(t('noteList.kanban.moved', { status: t(`noteFields.statuses.${to}`) }))
    return true
  }

  return { changeStatus }
}
