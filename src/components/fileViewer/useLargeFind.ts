// Find (⌘F) in a large text file: only the rows in view exist in the DOM, so
// the backend searches the file (`file_search`, plain text, ≤ 1 000 matches)
// and the large-text renderer scrolls to the current match (`target`). Shaped
// like the shell's page find, sharing its query / open state and field, so
// FindBar and the ⌘F routing need nothing new. Matches are not re-run when the
// file grows under Tail; `refresh()` re-runs on demand.
import { ref, watch, onScopeDispose, type Ref } from 'vue'
import { invoke } from '@/lib/tauri'
import { backendErrorText } from '@/lib/backendError'
import { i18n } from '@/i18n'
import { stepMatch } from '@/lib/pageFind'
import type { PageFind } from '@/composables/usePageFind'

const DEBOUNCE_MS = 300

/** 0-based line and char column (Unicode scalar values) of a match, and the query's length. */
export interface LargeFindTarget {
  line: number
  column: number
  length: number
}

export interface LargeFind extends PageFind {
  target: Ref<LargeFindTarget | null>
  /** More matches than the backend returns: only the first ones are stepped through. */
  capped: Ref<boolean>
  /** Why the last search failed (shown under the find bar). */
  error: Ref<string | null>
}

interface SearchResult {
  matches: Array<{ line: number; column: number }>
  capped: boolean
}

export function useLargeFind(
  page: PageFind,
  o: { projectPath: Ref<string>; path: Ref<string>; encoding: Ref<string | null>; active: Ref<boolean> },
): LargeFind {
  const count = ref(0)
  const current = ref(0)
  const capped = ref(false)
  const error = ref<string | null>(null)
  const target = ref<LargeFindTarget | null>(null)
  let matches: SearchResult['matches'] = []
  // A newer search (or a cleared one) makes a reply still on its way stale.
  let seq = 0
  let timer: ReturnType<typeof setTimeout> | null = null

  function point() {
    const m = matches[current.value - 1]
    target.value = m ? { line: m.line, column: m.column, length: page.query.value.length } : null
  }

  function clear() {
    matches = []
    count.value = 0
    current.value = 0
    capped.value = false
    error.value = null
    target.value = null
  }

  async function run() {
    const s = ++seq
    const needle = page.query.value
    if (!o.active.value || !page.open.value || !needle) {
      clear()
      return
    }
    try {
      const res = await invoke<SearchResult>('file_search', {
        projectPath: o.projectPath.value, filePath: o.path.value, encoding: o.encoding.value,
        needle, caseSensitive: page.caseSensitive.value,
      })
      if (s !== seq) return
      clear()
      matches = res.matches
      capped.value = res.capped
      count.value = matches.length
      current.value = matches.length ? 1 : 0
      point()
    } catch (e) {
      if (s !== seq) return
      clear()
      error.value = backendErrorText(e, i18n.global.t)
    }
  }

  function schedule() {
    if (timer) clearTimeout(timer)
    timer = setTimeout(() => void run(), DEBOUNCE_MS)
  }
  watch([page.query, page.caseSensitive, page.open, o.active, o.path, o.encoding], schedule)
  onScopeDispose(() => {
    seq++
    if (timer) clearTimeout(timer)
  })

  function step(delta: number) {
    if (!count.value) return
    current.value = stepMatch(current.value, count.value, delta)
    point()
  }

  const rerun = () => void run()
  return {
    enabled: page.enabled,
    open: page.open,
    query: page.query,
    caseSensitive: page.caseSensitive,
    inputEl: page.inputEl,
    openFind: page.openFind,
    closeFind: page.closeFind,
    count,
    current,
    step,
    refresh: rerun,
    refreshFrom: rerun,
    refreshKeep: () => {},
    target,
    capped,
    error,
  }
}
