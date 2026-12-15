// Reads the run's quote rows again when the live timeline names a set the
// loaded rows lack: a steer accepted after its sender stopped waiting,
// or sent from another window, arrives as a log record with its set.
import { watch, type Ref } from 'vue'
import { unseenQuoteSets } from '@/lib/quoteSetRefresh'
import type { StreamEntry } from '@/lib/streamEvents'

export function useQuoteSetRefresh(
  entries: Ref<readonly StreamEntry[]>,
  known: Ref<ReadonlyMap<string, unknown>>,
  runId: Ref<string | null>,
  load: (id: string | null) => unknown,
) {
  // Sets asked for in this run; a reload that still lacks one is not repeated on every entry.
  let asked = new Set<string>()
  watch(runId, () => { asked = new Set() })
  watch(
    () => entries.value.flatMap((e) => (e.kind === 'user' && e.quoteSet ? [e.quoteSet] : [])).join(),
    () => {
      if (unseenQuoteSets(entries.value, known.value, asked).length) void load(runId.value)
    },
    { flush: 'post' },
  )
}
