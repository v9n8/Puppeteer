// Change one note's status from the Notes frame (a Kanban card dropped on another column),
// saved the same way as the panel's field row: a regular note through the notes store
// (`setFields`, which puts the old value back on failure), a secret note through
// `secretNoteSetFields` (no Reveal; the content never comes back). Toasts "Moved to …" or
// the error; the caller gets whether it was saved, to put the card back when not.
import type { Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit } from '@tauri-apps/api/event'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { ITEM_CHANGED } from '@/lib/itemWindow'
import { secretNoteSetFields, type SecretNoteMeta } from '@/lib/secretVault'
import { vaultError } from '@/lib/secretVaultCore'
import type { ListRow, StatusKey } from '@/lib/noteListView'
import { useNotesStore } from '@/stores/notes'
import { logIgnored } from '@/lib/globalErrors'

/** `secretNotes`: the host's list of secret notes (scopes Secret / All), updated in place once saved. */
export function useNoteStatusChange(secretNotes?: Ref<SecretNoteMeta[]>) {
  const { t } = useI18n()
  const { toast } = useToast()
  const { toastError } = useFeatureErrorToast()
  const notes = useNotesStore()

  /** `failure` is the raw rejection (notes.failure), so a feature refusal can offer "Turn on in Features". */
  async function saveRegular(
    id: string,
    status: ListRow['status'],
  ): Promise<{ error: string | null; failure: unknown }> {
    notes.error = null
    const ok = await notes.setFields(id, { status })
    const error = ok ? null : notes.error ?? ''
    const failure = ok ? null : notes.failure
    notes.error = null
    // Tell the other webviews, as the panel does after a field change.
    if (ok) emit(ITEM_CHANGED, { kind: 'note' }).catch((err) => logIgnored('notes.statusChanged', err))
    return { error, failure }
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
    const secret = row.kind === 'secret'
    const { error, failure } = secret
      ? { error: await saveSecret(row.id, status), failure: null }
      : await saveRegular(row.id, status)
    if (error !== null) {
      const fallback = t('noteFields.saveFailed', { error })
      // A secret note's error is already a vault text; only a regular note can be a feature refusal.
      if (secret) toast.error(fallback)
      else toastError(failure, { fallback })
      return false
    }
    toast.success(t('noteList.kanban.moved', { status: t(`noteFields.statuses.${to}`) }))
    return true
  }

  return { changeStatus }
}
