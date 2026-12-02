<script setup lang="ts">
// "Unread (n)" at the top of the History column (UX-107): keeps only the
// sessions with the unread dot, and while on offers "Mark all as read" for the
// project. Its state lives in useRunHistoryList (per project); the number in
// "History · N" follows it. Hidden while nothing is unread and it is off.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { CheckCheck } from 'lucide-vue-next'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const { unreadOnly, unreadTotal, markAllRead } = useRunSession()

const label = computed(() => t('run.unread.filter', { n: unreadTotal.value }))
</script>

<template>
  <button
    v-if="unreadTotal > 0 || unreadOnly"
    type="button"
    class="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded px-1.5 text-2xs normal-case tracking-normal transition-colors hover:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
    :class="unreadOnly ? 'bg-accent/60 text-foreground' : 'text-muted-foreground'"
    :title="label"
    :aria-label="label"
    :aria-pressed="unreadOnly"
    @click="unreadOnly = !unreadOnly"
  >
    <span class="h-2 w-2 shrink-0 rounded-full bg-info" aria-hidden="true" />
    <span class="font-mono">{{ unreadTotal }}</span>
  </button>
  <button
    v-if="unreadOnly && unreadTotal > 0"
    type="button"
    class="inline-flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
    :title="t('run.unread.markAllRead')"
    :aria-label="t('run.unread.markAllRead')"
    @click="markAllRead"
  >
    <CheckCheck class="h-3.5 w-3.5" />
  </button>
</template>
