import { defineStore } from 'pinia'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { ref } from 'vue'
import type { NoteFieldsPatch, NoteWorkFields } from '@/lib/noteWork'

/**
 * Global quick-notes scratchpad, persisted in the app SQLite DB (notes table)
 * via Tauri commands. Each note has a short title + markdown content and may
 * optionally be linked to a project (`project_id`). Sessions (runs) are linked
 * many-to-many (`note_runs`, see lib/sessionLinks). Array order mirrors the
 * `position` column — drag-and-drop in the view reorders locally then persists
 * the new id order.
 *
 * Mutations apply optimistically for a snappy UI and refetch on error to resync.
 */
export interface Note extends NoteWorkFields {
  id: string
  title: string
  content: string
  project_id: string | null
  position: number
  created_at: string
  updated_at: string
  /** Linked sessions whose run still exists. */
  linked_run_count: number
}

export const useNotesStore = defineStore('notes', () => {
  const notes = ref<Note[]>([])
  const loading = ref(false)
  /** True after the first successful fetch: empty `notes` alone can't tell "not loaded" from "none". */
  const loaded = ref(false)
  const error = ref<string | null>(null)
  /**
   * The raw rejection behind `error`, valid only while `error` is set (callers clear `error` alone):
   * a toast reads it to tell a feature refusal (`feature_disabled: …`) apart.
   */
  const failure = ref<unknown>(null)

  async function fetchNotes(projectId?: string | null) {
    loading.value = true
    error.value = null
    failure.value = null
    try {
      notes.value = await invoke<Note[]>('list_notes', { projectId: projectId ?? null })
      loaded.value = true
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
    } finally {
      loading.value = false
    }
  }

  async function add(
    title: string,
    content: string,
    projectId?: string | null,
    runId?: string | null,
  ) {
    const t = title.trim()
    const c = content.trim()
    if (!t && !c) return
    try {
      const note = await invoke<Note>('add_note', {
        title: t,
        content: c,
        projectId: projectId ?? null,
        // The session it was written in becomes a `captured` link.
        runId: runId ?? null,
      })
      notes.value.unshift(note)
      return note
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
      await fetchNotes()
      // The refetch clears `error`; restore it, and rethrow so quick capture keeps the draft.
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
      throw e
    }
  }

  async function update(id: string, title: string, content: string) {
    const t = title.trim()
    const c = content.trim()
    if (!t && !c) return
    const n = notes.value.find(n => n.id === id)
    const prev = n ? { title: n.title, content: n.content } : null
    if (n) {
      n.title = t
      n.content = c // optimistic
    }
    try {
      await invoke('update_note', { id, title: t, content: c })
      if (n) n.updated_at = new Date().toISOString()
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
      if (n && prev) {
        n.title = prev.title
        n.content = prev.content
      }
    }
  }

  async function setProject(id: string, projectId: string | null) {
    const n = notes.value.find(n => n.id === id)
    const prev = n ? n.project_id : null
    if (n) n.project_id = projectId // optimistic
    try {
      await invoke('set_note_project', { id, projectId })
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
      if (n) n.project_id = prev
    }
  }

  /**
   * Change a note's work fields (optimistic). The backend validates and answers
   * with the stored note, which replaces the local one; on failure the old
   * values come back and `error` is set. Returns whether it saved. `patch`:
   * absent = keep, null = clear; clearing the date clears the time.
   */
  async function setFields(
    id: string,
    patch: NoteFieldsPatch,
  ): Promise<boolean> {
    const n = notes.value.find(n => n.id === id)
    const prev = n
      ? { due_date: n.due_date, due_time: n.due_time, priority: n.priority, status: n.status }
      : null
    if (n) {
      Object.assign(n, patch)
      if (patch.due_date === null) n.due_time = null
    }
    try {
      const saved = await invoke<Note>('set_note_fields', { id, patch })
      // Into the same object: views holding the selected note keep a live reference.
      const cur = notes.value.find(n => n.id === id)
      if (cur) Object.assign(cur, saved)
      return true
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
      if (n && prev) Object.assign(n, prev)
      return false
    }
  }

  async function remove(id: string) {
    const i = notes.value.findIndex(n => n.id === id)
    if (i === -1) return
    const [removed] = notes.value.splice(i, 1) // optimistic
    try {
      await invoke('delete_note', { id })
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
      notes.value.splice(i, 0, removed)
    }
  }

  /** Bulk-delete notes by id (optimistic), refetching to resync on error. */
  async function removeMany(ids: string[]) {
    if (ids.length === 0) return
    const target = new Set(ids)
    const snapshot = notes.value.slice()
    notes.value = notes.value.filter(n => !target.has(n.id)) // optimistic
    try {
      await invoke('delete_notes', { ids })
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
      notes.value = snapshot
    }
  }

  /**
   * Put the notes in the order of `ids` (every note, as the list's drag gives it),
   * then persist. An `ids` that is not exactly the loaded notes is ignored.
   */
  async function reorderIds(ids: string[]) {
    const byId = new Map(notes.value.map(n => [n.id, n]))
    const next = ids.flatMap(id => byId.get(id) ?? [])
    if (next.length !== notes.value.length || new Set(ids).size !== ids.length) return
    const snapshot = notes.value
    notes.value = next // optimistic
    try {
      await invoke('reorder_notes', { ids })
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
      failure.value = e
      notes.value = snapshot
    }
  }

  return { notes, loading, loaded, error, failure, fetchNotes, add, update, setProject, setFields, remove, removeMany, reorderIds }
})
