// The regular notes as list rows for the merged list of scope All
// (components/secretNotes/SecretNotesPane.vue): loaded when the scope turns on and
// kept fresh as scope Regular keeps its own list (components/items/ItemListPane.vue):
// ITEM_CHANGED from the other webviews, and a reload when the window gains focus,
// since the MCP sidecar writes without events. `busy` holds that reload back while a
// note is being edited.
import { computed, onBeforeUnmount, onMounted, watch, type Ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useNotesStore } from '@/stores/notes'
import { ITEM_CHANGED } from '@/lib/itemWindow'
import { noteListRow, type ListRow } from '@/lib/noteListView'

export function useRegularNoteRows(enabled: Ref<boolean>, busy: () => boolean) {
  const notes = useNotesStore()

  // The store keeps notes in `position` order: the index is the Manual rank.
  const rows = computed<ListRow[]>(() =>
    enabled.value ? notes.notes.map((n, i) => noteListRow({ ...n, position: i })) : [],
  )

  function reload() {
    if (enabled.value) void notes.fetchNotes()
  }

  watch(enabled, (on) => on && reload(), { immediate: true })

  let unlisten: UnlistenFn[] = []
  let unmounted = false
  onMounted(async () => {
    try {
      const offs = [
        await listen<{ kind?: string }>(ITEM_CHANGED, (e) => {
          if (!e.payload?.kind || e.payload.kind === 'note') reload()
        }),
        await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
          if (focused && !busy()) reload()
        }),
      ]
      if (unmounted) offs.forEach((off) => off())
      else unlisten = offs
    } catch {
      /* running outside the Tauri shell */
    }
  })
  onBeforeUnmount(() => {
    unmounted = true
    unlisten.forEach((off) => off())
    unlisten = []
  })

  return rows
}
