<script setup lang="ts">
// The steps a subagent took, inside the Agent card that started it
// (components/StreamLog.vue): folded to "N steps", open a list of one line per
// step (tool name and what it acts on, or the start of its text); a click on a
// line shows the step's input and output, or its full text. Which entries
// belong to a card is decided by lib/subagentGroups.
import { computed, ref, watch, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { BookOpen, Brain, ChevronRight, ListTree, MessageSquare, XCircle } from 'lucide-vue-next'
import type { StreamEntry } from '@/lib/streamEvents'
import { isShownStep, subagentStepCount, subagentStepDetail, subagentStepLine } from '@/lib/subagentGroups'

const props = defineProps<{
  entries: readonly StreamEntry[]
  /** Indices into `entries` of the subagent's entries, ascending. */
  children: number[]
  /** StreamLog's per-tool icon and colours, so a step looks like the card it would be. */
  toolStyle: (name: string) => { icon: Component; iconClass: string; nameClass: string }
  /** The steps holding a ⌘F hit (lib/turnActivity `subagentFindHits`): the list and their rows open so the highlight can land. */
  findRows?: readonly number[]
}>()
const { t } = useI18n()

const findRowSet = computed(() => new Set(props.findRows ?? []))
const choice = ref<boolean | undefined>(undefined)
// The reader's open / closed choice per row (entry index); without one, a ⌘F hit opens it.
const rowChoice = ref(new Map<number, boolean>())
// A new search hit beats an earlier "close", as for the turn's block.
watch(() => props.findRows, (hits) => {
  if (!hits?.length) return
  choice.value = undefined
  const next = new Map(rowChoice.value)
  for (const k of hits) next.delete(k)
  rowChoice.value = next
})
const open = computed(() => choice.value ?? findRowSet.value.size > 0)

const steps = computed(() => subagentStepCount(props.entries, props.children))
const rows = computed(() =>
  props.children.flatMap((k) => {
    const e = props.entries[k]
    return e && isShownStep(e) ? [{ k, e }] : []
  }),
)

const rowOpen = (k: number) => rowChoice.value.get(k) ?? findRowSet.value.has(k)
function toggleRow(k: number) {
  rowChoice.value = new Map(rowChoice.value).set(k, !rowOpen(k))
}
</script>

<template>
  <div class="px-3 py-1.5 border-t border-border">
    <button
      type="button"
      class="flex w-fit items-center gap-1.5 text-2xs text-foreground/50 hover:text-foreground transition-colors cursor-pointer"
      :aria-expanded="open"
      :title="open ? t('streamLog.subagent.collapse') : t('streamLog.subagent.expand')"
      @click="choice = !open"
    >
      <ChevronRight class="h-3 w-3 shrink-0 transition-transform" :class="{ 'rotate-90': open }" :stroke-width="2" />
      <ListTree class="h-3 w-3 shrink-0" :stroke-width="1.75" />
      <span class="whitespace-nowrap">{{ t('streamLog.activity.steps', steps) }}</span>
    </button>
    <ol v-if="open" class="mt-1 flex flex-col gap-0.5">
      <li v-for="{ k, e } in rows" :key="k" class="min-w-0">
        <button
          type="button"
          class="flex w-full min-w-0 items-center gap-1.5 rounded-sm px-1 py-0.5 text-left text-2xs hover:bg-foreground/[0.07] transition-colors cursor-pointer"
          :aria-expanded="rowOpen(k)"
          @click="toggleRow(k)"
        >
          <template v-if="e.kind === 'tool'">
            <component :is="toolStyle(e.name).icon" class="h-3 w-3 shrink-0" :class="toolStyle(e.name).iconClass" :stroke-width="1.75" />
            <span class="font-mono font-semibold shrink-0" :class="toolStyle(e.name).nameClass">{{ e.name }}</span>
          </template>
          <Brain v-else-if="e.kind === 'thinking'" class="h-3 w-3 shrink-0 text-foreground/40" :stroke-width="1.5" />
          <BookOpen v-else-if="e.kind === 'injected'" class="h-3 w-3 shrink-0 text-foreground/40" :stroke-width="1.75" />
          <MessageSquare v-else class="h-3 w-3 shrink-0 text-foreground/40" :stroke-width="1.75" />
          <span class="min-w-0 truncate text-foreground/60" :class="{ italic: e.kind === 'thinking' }">{{ subagentStepLine(e) }}</span>
          <XCircle
            v-if="e.kind === 'tool' && e.result?.is_error"
            class="ml-auto h-3 w-3 shrink-0 text-destructive"
            :stroke-width="1.75"
          />
        </button>
        <pre
          v-if="rowOpen(k)"
          class="ml-5 mt-0.5 mb-1 px-2 py-1 rounded-sm bg-black/20 dark:bg-black/25 text-2xs font-mono text-foreground/70 whitespace-pre-wrap break-words max-h-60 overflow-auto"
        >{{ subagentStepDetail(e) }}</pre>
      </li>
    </ol>
  </div>
</template>
