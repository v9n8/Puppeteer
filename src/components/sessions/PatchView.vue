<script setup lang="ts">
// One file of a git patch in the Changed files tab: hunk headers, then unified
// rows tinted like DiffView, with old / new line numbers. Each row carries its
// kind and line numbers (`diffLineAttrs`, the file's path on the root) so a
// quote can anchor on it, and `data-hit` for find; `current` rings the find hit
// being shown. With `commentable`, a gutter button on a line quotes it into the
// composer (TU-02).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { MessageSquarePlus } from 'lucide-vue-next'
import { diffLineAttrs, diffTextAttr } from '@/lib/diffAnchor'
import type { PatchFile, PatchLine } from '@/lib/gitPatch'

const props = defineProps<{
  file: PatchFile
  current?: { hunk: number; line: number } | null
  commentable?: boolean
}>()
const emit = defineEmits<{ comment: [lineEl: HTMLElement] }>()

const { t } = useI18n()

function isCurrent(hi: number, li: number): boolean {
  return props.current?.hunk === hi && props.current?.line === li
}

// Each hunk's first line as an index over the whole file: a line's order in the diff.
const hunkStarts = computed(() => {
  let n = 0
  return props.file.hunks.map((h) => {
    const at = n
    n += h.lines.length
    return at
  })
})

function lineAttrs(row: PatchLine, hi: number, li: number): Record<string, string> {
  return row.kind === 'note' ? {} : diffLineAttrs(row.kind, row.oldNo, row.newNo, hunkStarts.value[hi] + li)
}

function commentOn(e: MouseEvent) {
  const line = (e.currentTarget as HTMLElement).closest<HTMLElement>('[data-line-kind]')
  if (line) emit('comment', line)
}
</script>

<template>
  <p v-if="file.binary" class="rounded-md border border-border px-3 py-2 text-xs text-muted-foreground">
    {{ t('run.changedFiles.binaryNotice') }}
  </p>
  <p v-else-if="!file.hunks.length" class="rounded-md border border-border px-3 py-2 text-xs text-muted-foreground">
    {{ t('run.changedFiles.noTextChange') }}
  </p>
  <div v-else :data-diff-path="file.path" class="overflow-hidden rounded-md border border-border font-mono text-2xs leading-relaxed">
    <template v-for="(hunk, hi) in file.hunks" :key="hi">
      <div class="bg-foreground/3 px-3 py-0.5 text-foreground/45 select-none [overflow-wrap:anywhere]">{{ hunk.header }}</div>
      <div
        v-for="(row, li) in hunk.lines"
        :key="li"
        class="group relative flex"
        :class="[
          row.kind === 'add' ? 'bg-emerald-500/10 dark:bg-emerald-500/8' : '',
          row.kind === 'del' ? 'bg-red-500/10 dark:bg-red-500/8' : '',
          isCurrent(hi, li) ? 'ring-2 ring-inset ring-primary' : '',
        ]"
        :data-hit="`${hi}-${li}`"
        v-bind="lineAttrs(row, hi, li)"
      >
        <span class="w-10 shrink-0 px-1 text-right tabular-nums text-foreground/30 select-none">{{ row.oldNo ?? '' }}</span>
        <span class="w-10 shrink-0 border-r border-border px-1 text-right tabular-nums text-foreground/30 select-none">{{ row.newNo ?? '' }}</span>
        <span
          class="relative w-4 shrink-0 text-center select-none"
          :class="{
            'text-emerald-600 dark:text-emerald-400/80': row.kind === 'add',
            'text-red-600 dark:text-red-400/80': row.kind === 'del',
          }"
        >{{ row.kind === 'add' ? '+' : row.kind === 'del' ? '−' : '' }}<button
          v-if="commentable && row.kind !== 'note'"
          type="button"
          class="absolute inset-0 flex items-center justify-center bg-card text-primary opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
          :title="t('misc.diff.commentTip')"
          :aria-label="t('misc.diff.commentTip')"
          @mousedown.prevent
          @click.stop="commentOn"
        ><MessageSquarePlus class="h-3 w-3" aria-hidden="true" /></button></span>
        <span
          v-bind="row.kind === 'note' ? {} : diffTextAttr(row.text)"
          class="min-w-0 flex-1 whitespace-pre-wrap break-words px-2 [overflow-wrap:anywhere]"
          :class="{
            'text-emerald-700 dark:text-emerald-100/90': row.kind === 'add',
            'text-red-700 dark:text-red-200/90': row.kind === 'del',
            'text-foreground/60': row.kind === 'ctx',
            'italic text-foreground/40': row.kind === 'note',
          }"
        >{{ row.text || ' ' }}</span>
      </div>
    </template>
  </div>
</template>
