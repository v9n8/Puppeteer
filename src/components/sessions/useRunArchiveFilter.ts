// History's archive side (CA-08): the list leaves archived sessions out, and the
// "Archived (n)" button turns it into the list of those only. Part of
// useRunHistoryList: it gets the runs that passed the search and hands back those
// of the chosen view, before the flag filter.
import { computed, reactive, type ComputedRef } from 'vue'
import type { RunRecord } from '@/stores/runs'
import { archivedCount, filterByArchive, type ArchiveView } from '@/lib/runArchive'
import { listenRunUnarchived } from '@/composables/useRunArchiveAction'

/** The view of each project, kept while the app is open, like the flag filter. */
const viewByProject = reactive(new Map<string, ArchiveView>())

export function useRunArchiveFilter(
  projectId: ComputedRef<string>,
  searchedRuns: ComputedRef<RunRecord[]>,
) {
  // A message sent to an archived session brings it back here too (the main
  // window also listens without a session screen; once per window either way).
  void listenRunUnarchived()

  const archiveView = computed<ArchiveView>({
    get: () => viewByProject.get(projectId.value) ?? 'live',
    set: (value) => { viewByProject.set(projectId.value, value) },
  })
  const archivedTotal = computed(() => archivedCount(searchedRuns.value))
  const archiveFilteredRuns = computed(() => filterByArchive(searchedRuns.value, archiveView.value))

  return { archiveView, archivedTotal, archiveFilteredRuns }
}
