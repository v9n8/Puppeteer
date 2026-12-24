import { readonly, ref, watch, type Ref } from 'vue'
import { useTimeoutFn } from '@vueuse/core'
import { SEARCH_DEBOUNCE_MS, searchApplyDelay } from '@/lib/searchDebounce'

/**
 * A search box over data: `typed` is bound to the input, `applied` is what the list
 * filters on / the query asks for. Each keystroke over a large list or a backend query
 * would freeze the app, so `applied` follows 1 s after the last keystroke, and at once
 * when the box is emptied or `flush()` runs (Enter). Pass an existing ref (a
 * defineModel) as `typed` to debounce a box the parent owns.
 */
export function useDebouncedSearch(typed: Ref<string> = ref(''), ms = SEARCH_DEBOUNCE_MS) {
  const applied = ref(typed.value)
  const timer = useTimeoutFn(() => {
    applied.value = typed.value
  }, ms, { immediate: false })
  function flush() {
    timer.stop()
    // Only surrounding spaces differ: the search is the same, so its watchers stay quiet.
    if (typed.value.trim() !== applied.value.trim()) applied.value = typed.value
  }
  // Sync, so an emptied box is applied before anything reads `applied` again.
  watch(typed, (text) => (searchApplyDelay(text, applied.value, ms) === 0 ? flush() : timer.start()), {
    flush: 'sync',
  })
  return { typed, applied: readonly(applied), flush }
}
