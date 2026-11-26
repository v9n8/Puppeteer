<script setup lang="ts">
// "Archived (n)" at the top of the History column (CA-08): switches the list to the
// archived sessions and back. Its state lives in useRunHistoryList (per project);
// the number in "History · N" follows it. Hidden while there is nothing archived
// and the list is the usual one.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Archive } from 'lucide-vue-next'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const { archiveView, archivedTotal } = useRunSession()

const showingArchived = computed(() => archiveView.value === 'archived')
const label = computed(() =>
  showingArchived.value ? t('run.archive.backToHistory') : t('run.archive.filter', { n: archivedTotal.value }),
)
</script>

<template>
  <button
    v-if="archivedTotal > 0 || showingArchived"
    type="button"
    class="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded px-1.5 text-2xs normal-case tracking-normal transition-colors hover:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
    :class="showingArchived ? 'bg-accent/60 text-foreground' : 'text-muted-foreground'"
    :title="label"
    :aria-label="label"
    :aria-pressed="showingArchived"
    @click="archiveView = showingArchived ? 'live' : 'archived'"
  >
    <Archive class="h-3 w-3 shrink-0" />
    <span class="font-mono">{{ archivedTotal }}</span>
  </button>
</template>
