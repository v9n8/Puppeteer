<script setup lang="ts">
// One file of a git patch in the Changed files tab: hunk headers, then unified
// rows tinted like DiffView, with old / new line numbers. Each row carries its
// path, line numbers and kind as data attributes, so a later feature can anchor
// on a line; `current` rings the find hit being shown.
import { useI18n } from 'vue-i18n'
import type { PatchFile } from '@/lib/gitPatch'

const props = defineProps<{
  file: PatchFile
  current?: { hunk: number; line: number } | null
}>()

const { t } = useI18n()

function isCurrent(hi: number, li: number): boolean {
  return props.current?.hunk === hi && props.current?.line === li
}
</script>

<template>
  <p v-if="file.binary" class="rounded-md border border-border px-3 py-2 text-xs text-muted-foreground">
    {{ t('run.changedFiles.binaryNotice') }}
  </p>
  <p v-else-if="!file.hunks.length" class="rounded-md border border-border px-3 py-2 text-xs text-muted-foreground">
    {{ t('run.changedFiles.noTextChange') }}
  </p>
  <div v-else class="overflow-hidden rounded-md border border-border font-mono text-2xs leading-relaxed">
    <template v-for="(hunk, hi) in file.hunks" :key="hi">
      <div class="bg-foreground/3 px-3 py-0.5 text-foreground/45 select-none [overflow-wrap:anywhere]">{{ hunk.header }}</div>
      <div
        v-for="(row, li) in hunk.lines"
        :key="li"
        class="flex"
        :class="[
          row.kind === 'add' ? 'bg-emerald-500/10 dark:bg-emerald-500/8' : '',
          row.kind === 'del' ? 'bg-red-500/10 dark:bg-red-500/8' : '',
          isCurrent(hi, li) ? 'ring-2 ring-inset ring-primary' : '',
        ]"
        :data-hit="`${hi}-${li}`"
        :data-path="file.path"
        :data-kind="row.kind"
        :data-old="row.oldNo"
        :data-new="row.newNo"
      >
        <span class="w-10 shrink-0 px-1 text-right tabular-nums text-foreground/30 select-none">{{ row.oldNo ?? '' }}</span>
        <span class="w-10 shrink-0 border-r border-border px-1 text-right tabular-nums text-foreground/30 select-none">{{ row.newNo ?? '' }}</span>
        <span
          class="w-4 shrink-0 text-center select-none"
          :class="{
            'text-emerald-600 dark:text-emerald-400/80': row.kind === 'add',
            'text-red-600 dark:text-red-400/80': row.kind === 'del',
          }"
        >{{ row.kind === 'add' ? '+' : row.kind === 'del' ? '−' : '' }}</span>
        <span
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
