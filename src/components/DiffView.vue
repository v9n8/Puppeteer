<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { MessageSquarePlus } from 'lucide-vue-next'
import { computeDiff } from '@/lib/diff'
import { diffLineAttrs, diffTextAttr } from '@/lib/diffAnchor'
import { DIFF_ADD_ROW, DIFF_ADD_STAT, DIFF_ADD_TEXT, DIFF_DEL_ROW, DIFF_DEL_STAT, DIFF_DEL_TEXT } from '@/lib/diffTone'
import { splitDiffRows, type SplitCell } from '@/lib/diffSplit'

const { t } = useI18n()

const props = defineProps<{
  before: string
  after: string
  /** Unchanged-line padding kept around each change before folding. */
  context?: number
  /** Two columns (before | after) instead of one unified list. */
  split?: boolean
  /** The file shown: lines then carry anchors a quote can be read back from (TU-02). */
  path?: string
  /** A "Comment" button in each line's gutter (needs `path`). */
  commentable?: boolean
}>()
const emit = defineEmits<{ comment: [lineEl: HTMLElement] }>()

const result = computed(() => computeDiff(props.before, props.after, { context: props.context ?? 3 }))
const splitRows = computed(() => (props.split ? splitDiffRows(result.value.rows) : []))

function cellAttrs(cell: SplitCell | null): Record<string, string> {
  return props.path && cell ? diffLineAttrs(cell.type, cell.oldNo, cell.newNo, cell.row) : {}
}
/** The line element a gutter button sits in. */
function commentOn(e: MouseEvent) {
  const line = (e.currentTarget as HTMLElement).closest<HTMLElement>('[data-line-kind]')
  if (line) emit('comment', line)
}
</script>

<template>
  <!-- Two columns: removed lines on the left, added on the right -->
  <div
    v-if="split"
    :data-diff-path="path"
    class="rounded-md border border-border overflow-hidden font-mono text-2xs leading-relaxed max-h-[28rem] overflow-y-auto"
  >
    <div v-for="(row, i) in splitRows" :key="i" class="flex">
      <span
        v-if="row.type === 'fold'"
        class="w-full bg-foreground/2 px-3 py-0.5 text-center text-2xs text-muted-foreground select-none"
      >{{ t('misc.diff.unchangedLines', { count: row.count }) }}</span>
      <template v-else>
        <div
          v-for="(cell, side) in [row.left, row.right]"
          :key="side"
          class="group relative flex min-w-0 flex-1"
          v-bind="cellAttrs(cell)"
          :class="[
            side === 0 ? 'border-r border-border' : '',
            cell?.type === 'add' ? DIFF_ADD_ROW : '',
            cell?.type === 'del' ? DIFF_DEL_ROW : '',
          ]"
        >
          <span class="relative w-9 shrink-0 px-1 text-right tabular-nums text-muted-foreground select-none">{{ cell?.no ?? '' }}<button
            v-if="commentable && path && cell"
            type="button"
            class="absolute inset-0 flex items-center justify-center bg-card text-primary opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
            :title="t('misc.diff.commentTip')"
            :aria-label="t('misc.diff.commentTip')"
            @mousedown.prevent
            @click.stop="commentOn"
          ><MessageSquarePlus class="h-3 w-3" aria-hidden="true" /></button></span>
          <span
            v-bind="path && cell ? diffTextAttr(cell.text) : {}"
            class="min-w-0 flex-1 px-2 whitespace-pre-wrap break-words"
            :class="{
              [DIFF_ADD_TEXT]: cell?.type === 'add',
              [DIFF_DEL_TEXT]: cell?.type === 'del',
              'text-muted-foreground': cell?.type === 'ctx',
            }"
          >{{ cell ? (cell.text || ' ') : ' ' }}</span>
        </div>
      </template>
    </div>
  </div>
  <div v-else :data-diff-path="path" class="rounded-md border border-border overflow-hidden font-mono text-2xs leading-relaxed max-h-[28rem] overflow-y-auto">
    <div
      v-for="(row, i) in result.rows"
      :key="i"
      v-bind="path && row.type !== 'fold' ? diffLineAttrs(row.type, row.oldNo, row.newNo, i) : {}"
      class="group relative flex"
      :class="{
        [DIFF_ADD_ROW]: row.type === 'add',
        [DIFF_DEL_ROW]: row.type === 'del',
        'bg-foreground/2': row.type === 'fold',
      }"
    >
      <!-- Fold marker for collapsed unchanged runs -->
      <template v-if="row.type === 'fold'">
        <span class="w-full px-3 py-0.5 text-center text-2xs text-muted-foreground select-none">
          {{ t('misc.diff.unchangedLines', { count: row.count }) }}
        </span>
      </template>
      <template v-else>
        <!-- Old / new line-number gutters -->
        <span class="w-9 shrink-0 px-1 text-right tabular-nums text-muted-foreground select-none">{{ row.oldNo ?? '' }}</span>
        <span class="w-9 shrink-0 px-1 text-right tabular-nums text-muted-foreground select-none border-r border-border">{{ row.newNo ?? '' }}</span>
        <!-- +/- marker -->
        <span
          class="relative w-4 shrink-0 text-center select-none"
          :class="{
            [DIFF_ADD_STAT]: row.type === 'add',
            [DIFF_DEL_STAT]: row.type === 'del',
            'text-muted-foreground': row.type === 'ctx',
          }"
        >{{ row.type === 'add' ? '+' : row.type === 'del' ? '−' : '' }}<button
          v-if="commentable && path"
          type="button"
          class="absolute inset-0 flex items-center justify-center bg-card text-primary opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
          :title="t('misc.diff.commentTip')"
          :aria-label="t('misc.diff.commentTip')"
          @mousedown.prevent
          @click.stop="commentOn"
        ><MessageSquarePlus class="h-3 w-3" aria-hidden="true" /></button></span>
        <!-- Line text -->
        <span
          v-bind="path ? diffTextAttr(row.text) : {}"
          class="min-w-0 flex-1 px-2 whitespace-pre-wrap break-words [overflow-wrap:anywhere]"
          :class="{
            [DIFF_ADD_TEXT]: row.type === 'add',
            [DIFF_DEL_TEXT]: row.type === 'del',
            'text-muted-foreground': row.type === 'ctx',
          }"
        >{{ row.text || ' ' }}</span>
      </template>
    </div>
  </div>
</template>
