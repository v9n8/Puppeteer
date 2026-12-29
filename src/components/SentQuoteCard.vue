<script setup lang="ts">
// One quote on a sent message (UX-29) in the Quote style (DS-3): its number, the
// excerpt, the note under a dashed line and, for a file, the path. Excerpt and
// note are cut to two lines each until "Show more" (UX-92). The card is plain
// text so it can be selected (WebKit selects nothing inside a <button>); only
// the arrow icon leads to the source, when it is still there. Its hover tint is
// `foreground/5`, not `accent`: in the dark theme `accent` is the bubble's own
// colour, so it did not show. A gone source is dashed; a card with no link by
// rule (the side chat's log) is neither dashed nor labelled. Both buttons are
// 28px targets; negative margins keep them from spreading the card.
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowUpRight, ChevronDown, CornerDownRight, FileSymlink, FileText, Unlink } from 'lucide-vue-next'
import { quoteSourceLabel, type QuoteCard } from '@/lib/quote'
import QuoteExcerpt from './QuoteExcerpt.vue'

const props = defineProps<{ card: QuoteCard; index: number }>()
const emit = defineEmits<{ open: [] }>()

const { t } = useI18n()

const isFile = computed(() => props.card.quote.kind === 'file')
const gone = computed(() => (props.card.quote.kind === 'entry' || props.card.quote.kind === 'prompt') && !props.card.jumpable && !props.card.linkless)
const title = computed(() => (isFile.value ? t('streamLog.quotes.openFile') : t('streamLog.quotes.goToSource')))
const sourceLabel = computed(() => {
  const q = props.card.quote
  if (q.kind !== 'file' || !q.path) return ''
  const lines = q.line_start == null ? undefined : { start: q.line_start, end: q.line_end ?? q.line_start }
  return quoteSourceLabel({ path: q.path, ...(lines ? { lines } : {}), ...(q.side === 'old' ? { side: 'old' as const } : {}) })
})

const expanded = ref(false)
// Whether the cut hides anything: measured while cut, kept while expanded.
const clipped = ref(false)
const textRef = ref<HTMLElement | null>(null)
let ro: ResizeObserver | null = null

function measure() {
  if (expanded.value || !textRef.value) return
  const cut = textRef.value.querySelectorAll<HTMLElement>('.line-clamp-2')
  clipped.value = Array.from(cut).some((el) => el.scrollHeight > el.clientHeight + 1)
}

onMounted(() => {
  measure()
  ro = new ResizeObserver(measure)
  if (textRef.value) ro.observe(textRef.value)
})
onBeforeUnmount(() => ro?.disconnect())
</script>

<template>
  <div
    class="group flex w-full items-start gap-2 rounded-md border border-border bg-card px-2.5 py-2 text-left"
    :class="gone ? 'border-dashed' : ''"
  >
    <span class="mt-0.5 flex min-h-5 min-w-5 shrink-0 items-center justify-center rounded-[4px] bg-muted px-1 text-2xs font-semibold text-muted-foreground">{{ index + 1 }}</span>
    <div class="min-w-0 flex-1">
      <div ref="textRef">
        <QuoteExcerpt
          :text="card.quote.excerpt"
          :mono="isFile"
          :lines="expanded ? undefined : 2"
          :class="isFile ? 'text-xs leading-[1.5]' : 'text-md leading-[1.6]'"
        />
        <div v-if="card.quote.note" class="mt-1.5 flex gap-1.5 border-t border-dashed border-border pt-1.5 text-foreground">
          <CornerDownRight class="mt-0.5 h-3.5 w-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
          <span
            class="min-w-0 whitespace-pre-wrap text-md leading-[1.6] [overflow-wrap:anywhere]"
            :class="expanded ? 'block' : 'line-clamp-2'"
          >{{ card.quote.note }}</span>
        </div>
      </div>
      <span v-if="isFile" class="mt-1 flex items-center gap-1 text-2xs text-muted-foreground">
        <FileText class="h-3.5 w-3.5 shrink-0" />
        <span class="truncate font-mono">{{ sourceLabel }}</span>
      </span>
      <span v-else-if="gone" class="mt-1 flex items-center gap-1 text-2xs italic text-muted-foreground">
        <Unlink class="h-3.5 w-3.5 shrink-0" />
        {{ t('streamLog.quotes.sourceGone') }}
      </span>
      <button
        v-if="clipped"
        type="button"
        class="-mb-2 -ml-1 inline-flex h-7 items-center gap-1 rounded-sm px-1 text-xs text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :aria-expanded="expanded"
        @click="expanded = !expanded"
      >
        <ChevronDown class="h-3.5 w-3.5 transition-transform" :class="expanded ? 'rotate-180' : ''" aria-hidden="true" />
        {{ expanded ? t('common.showLess') : t('common.showMore') }}
      </button>
    </div>
    <button
      v-if="card.jumpable"
      type="button"
      class="-m-[7px] -mt-[3px] flex h-7 w-7 shrink-0 items-center justify-center rounded-sm text-muted-foreground opacity-0 transition-[opacity,color,background-color] hover:bg-foreground/5 hover:text-primary focus-visible:opacity-100 focus-visible:text-primary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring pointer-coarse:opacity-100 group-hover:opacity-100"
      :title="title"
      :aria-label="title"
      @click="emit('open')"
    >
      <component :is="isFile ? FileSymlink : ArrowUpRight" class="h-3.5 w-3.5" aria-hidden="true" />
    </button>
  </div>
</template>
