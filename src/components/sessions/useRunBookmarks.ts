// The open run's bookmarks, placed on the session's prompt list. Anchored on
// `sessionTurns` (byte offset + label of each prompt record), never on the DOM,
// which only holds a window of the log. Split out of useRunLog to keep it small.
import { shallowRef, computed, watch, type Ref } from 'vue'
import { bookmarkKey, placeBookmarks, type RunBookmark } from '@/lib/bookmarks'
import type { SessionTurn } from '@/lib/sessionTurnScan'

export function useRunBookmarks(
  listBookmarks: (runId: string) => Promise<RunBookmark[]>,
  currentRunId: Ref<string | null>,
  sessionTurns: Ref<SessionTurn[]>,
) {
  const bookmarks = shallowRef<RunBookmark[]>([])

  async function loadBookmarks(runId: string | null) {
    if (!runId) return
    try {
      const rows = await listBookmarks(runId)
      if (currentRunId.value === runId) bookmarks.value = rows
    } catch {
      if (currentRunId.value === runId) bookmarks.value = []
    }
  }

  watch(
    currentRunId,
    (id) => {
      bookmarks.value = []
      void loadBookmarks(id)
    },
    { immediate: true },
  )

  const placedBookmarks = computed(() => placeBookmarks(bookmarks.value, sessionTurns.value))
  const bookmarkByTurn = computed(
    () => new Map(placedBookmarks.value.map((p) => [bookmarkKey(p.seq, p.bookmark.side), p.bookmark])),
  )

  return { bookmarks, loadBookmarks, placedBookmarks, bookmarkByTurn }
}
