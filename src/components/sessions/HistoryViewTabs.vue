<script setup lang="ts">
// History, Archive and Snoozed (TU-11) as tabs at the top of the History column (UX-170). A tab
// shows only while the project has sessions on its side; its number is what it
// lists under the search and the shared flag filter. State lives in
// useRunArchiveFilter (per project).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlarmClock, Archive, History } from 'lucide-vue-next'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const { archiveView, archiveSides, archiveTabCounts } = useRunSession()

const tabs = computed(() => ([
  { view: 'live', icon: History, label: t('run.archive.tabHistory', { n: archiveTabCounts.value.live }) },
  { view: 'archived', icon: Archive, label: t('run.archive.tabArchived', { n: archiveTabCounts.value.archived }) },
  { view: 'snoozed', icon: AlarmClock, label: t('snooze.tab', { n: archiveTabCounts.value.snoozed }) },
] as const).filter((tab) => archiveSides.value[tab.view] > 0))
</script>

<template>
  <div v-if="tabs.length" role="tablist" class="inline-flex shrink-0 items-center gap-0.5">
    <button
      v-for="tab in tabs"
      :key="tab.view"
      type="button"
      role="tab"
      class="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded px-1.5 text-2xs transition-colors hover:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      :class="archiveView === tab.view ? 'bg-accent/60 text-foreground' : 'text-muted-foreground'"
      :title="tab.label"
      :aria-label="tab.label"
      :aria-selected="archiveView === tab.view"
      @click="archiveView = tab.view"
    >
      <component :is="tab.icon" class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span class="font-mono">{{ archiveTabCounts[tab.view] }}</span>
    </button>
  </div>
</template>
