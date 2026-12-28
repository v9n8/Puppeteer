<script setup lang="ts">
// The header of one turn's folded work: "N steps · M files edited · K errors ·
// 12.3s". While the turn runs it ends on the agent's latest folded narration,
// cut to one line, or a live "working…" before there is one. Clicking it shows
// or hides the turn's tool calls, file edits, thinking and narration.
// components/StreamLog.vue places it above the block's first entry; which
// entries fold is decided by lib/turnActivity.
import { useI18n } from 'vue-i18n'
import { ChevronRight, ListTree } from 'lucide-vue-next'
import { formatActivityDuration, type TurnActivity } from '@/lib/turnActivity'

defineProps<{
  block: TurnActivity
  open: boolean
}>()

defineEmits<{ (e: 'toggle'): void }>()

const { t } = useI18n()
</script>

<template>
  <button
    type="button"
    class="flex w-fit max-w-full h-7 items-center gap-1.5 rounded-sm border border-border bg-background px-2 text-left text-xs leading-[1.6] text-muted-foreground select-none transition-colors hover:bg-accent hover:text-foreground cursor-pointer"
    :aria-expanded="open"
    :title="open ? t('streamLog.activity.collapse') : t('streamLog.activity.expand')"
    @click="$emit('toggle')"
  >
    <ChevronRight
      class="h-3.5 w-3.5 shrink-0 text-foreground/40 transition-transform"
      :class="{ 'rotate-90': open }"
    />
    <ListTree class="h-3.5 w-3.5 shrink-0 text-foreground/40" />
    <span class="shrink-0 whitespace-nowrap">{{ t('streamLog.activity.steps', block.steps) }}</span>
    <template v-if="block.filesEdited">
      <span class="text-muted-foreground">·</span>
      <span class="shrink-0 whitespace-nowrap">{{ t('streamLog.activity.filesEdited', block.filesEdited) }}</span>
    </template>
    <template v-if="block.errors">
      <span class="text-muted-foreground">·</span>
      <span class="shrink-0 whitespace-nowrap text-destructive/80">{{ t('streamLog.activity.errors', block.errors) }}</span>
    </template>
    <span v-if="block.running && block.preview" class="ml-1 min-w-0 flex-1 truncate text-warning/80">{{ block.preview }}</span>
    <span v-else-if="block.running" class="ml-auto shrink-0 text-2xs text-warning/80 animate-pulse">
      {{ t('streamLog.activity.working') }}
    </span>
    <span v-else-if="block.durationMs" class="ml-auto shrink-0 text-2xs font-mono tabular-nums text-muted-foreground">
      {{ formatActivityDuration(block.durationMs) }}
    </span>
  </button>
</template>
