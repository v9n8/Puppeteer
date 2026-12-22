// History's archive side (CA-08, UX-170): the History, Archive and Snoozed (TU-11) tabs. Part of
// useRunHistoryList: it gets the runs that passed the search and the flag filter
// (shared by both tabs) and hands back those of the chosen tab. A tab shows only
// while the project has sessions on its side, whatever the filters keep.
import { computed, reactive, watch, type ComputedRef } from 'vue'
import type { RunRecord } from '@/stores/runs'
import { archiveSideCounts, fallbackArchiveView, filterByArchive, type ArchiveView } from '@/lib/runArchive'
import { listenRunUnarchived } from '@/composables/useRunArchiveAction'
import { useSnoozedRunsStore } from '@/stores/snoozedRuns'

/** The view of each project, kept while the app is open, like the flag filter. */
const viewByProject = reactive(new Map<string, ArchiveView>())

export function useRunArchiveFilter(
  projectId: ComputedRef<string>,
  filteredRuns: ComputedRef<RunRecord[]>,
  projectRuns: ComputedRef<RunRecord[]>,
) {
  // A message sent to an archived session brings it back here too (the main
  // window also listens without a session screen; once per window either way).
  void listenRunUnarchived()
  const snoozedRuns = useSnoozedRunsStore()
  // A worker goes with its conductor, like an archive.
  const isSnoozed = (run: { id: string; conductor_run_id?: string | null }) =>
    snoozedRuns.isSnoozed(run.conductor_run_id ?? run.id)

  const archiveView = computed<ArchiveView>({
    get: () => viewByProject.get(projectId.value) ?? 'live',
    set: (value) => { viewByProject.set(projectId.value, value) },
  })
  /** Sessions on each side before any filter: a tab with none is hidden. */
  const archiveSides = computed(() => archiveSideCounts(projectRuns.value, isSnoozed))
  /** The number on each tab: what that tab lists under the search and the flag filter. */
  const archiveTabCounts = computed(() => archiveSideCounts(filteredRuns.value, isSnoozed))
  const archiveFilteredRuns = computed(() => filterByArchive(filteredRuns.value, archiveView.value, isSnoozed))

  // The tab in view lost its last session: move to the other one rather than
  // leave the user on a hidden, empty tab.
  watch([archiveView, archiveSides], ([view, sides]) => {
    const next = fallbackArchiveView(view, sides)
    if (next !== view) archiveView.value = next
  }, { immediate: true })

  return { archiveView, archiveSides, archiveTabCounts, archiveFilteredRuns }
}
