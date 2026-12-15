<script setup lang="ts">
// The History unread filter (UX-107) keeps only unread sessions and offers
// "Mark all as read" while active. Its state lives in useRunHistoryList per project.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { CheckCheck, Mail } from 'lucide-vue-next'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const { unreadOnly, unreadTotal, markAllRead } = useRunSession()

const label = computed(() => t('run.unread.filter', { n: unreadTotal.value }))
</script>

<template>
  <button
    v-if="unreadTotal > 0 || unreadOnly"
    type="button"
    class="inline-flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded transition-colors hover:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
    :class="unreadOnly ? 'bg-accent/60 text-foreground' : 'text-muted-foreground'"
    :title="label"
    :aria-label="label"
    :aria-pressed="unreadOnly"
    @click="unreadOnly = !unreadOnly"
  >
    <Mail class="h-3.5 w-3.5" aria-hidden="true" />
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
