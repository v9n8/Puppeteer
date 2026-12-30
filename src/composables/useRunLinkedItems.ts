// The notes a session is linked to, loaded once for the info bar's Links menu
// (SessionLinksMenu): one request, not one per menu. Resyncs on `item:changed`
// (links, renames and deletes all emit it), debounced.
import { computed, onBeforeUnmount, onMounted, ref, watch, type Ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ITEM_CHANGED } from '@/lib/itemWindow'
import { listRunItems, type RunLinkedItem } from '@/lib/sessionLinks'

export function useRunLinkedItems(runId: Ref<string | null>) {
  const items = ref<RunLinkedItem[]>([])

  const notes = computed(() => items.value.filter((i) => i.kind === 'note'))

  let loadSeq = 0
  async function load() {
    const id = runId.value
    const seq = ++loadSeq
    if (!id) {
      items.value = []
      return
    }
    // An extra: a failed load keeps what is shown.
    const it = await listRunItems(id).catch(() => null)
    if (seq !== loadSeq) return
    if (it) items.value = it
  }

  watch(runId, load, { immediate: true })

  let unlisten: UnlistenFn[] = []
  let timer: ReturnType<typeof setTimeout> | null = null

  function scheduleLoad() {
    if (timer) clearTimeout(timer)
    timer = setTimeout(() => void load(), 300)
  }

  onMounted(async () => {
    try {
      unlisten.push(await listen(ITEM_CHANGED, scheduleLoad))
    } catch {
      /* running outside the Tauri shell */
    }
  })

  onBeforeUnmount(() => {
    if (timer) clearTimeout(timer)
    unlisten.forEach((off) => off())
    unlisten = []
  })

  return { notes }
}
