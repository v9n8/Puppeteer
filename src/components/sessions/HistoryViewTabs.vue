<script setup lang="ts">
// History and Archive as two tabs at the top of the History column (UX-170). A tab
// shows only while the project has sessions on its side; its number is what it
// lists under the search and the shared flag filter. State lives in
// useRunArchiveFilter (per project). The session list they switch is in
// RunSessionRail, so the rail passes the id prefix it labels that panel with.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Archive, History } from 'lucide-vue-next'
import { onTablistKeydown } from '@/lib/tablistKeys'
import { useRunSession } from './useRunSession'

defineProps<{ uid: string }>()

const { t } = useI18n()
const { archiveView, archiveSides, archiveTabCounts } = useRunSession()

const tabs = computed(() => ([
  { view: 'live', icon: History, label: t('run.archive.tabHistory', { n: archiveTabCounts.value.live }) },
  { view: 'archived', icon: Archive, label: t('run.archive.tabArchived', { n: archiveTabCounts.value.archived }) },
] as const).filter((tab) => archiveSides.value[tab.view] > 0))
</script>

<template>
  <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
  <div v-if="tabs.length" role="tablist" :aria-label="t('run.archive.tabs')" class="inline-flex shrink-0 items-center gap-0.5" @keydown="onTablistKeydown">
    <button
      v-for="tab in tabs"
      :id="`${uid}-history-${tab.view}`"
      :key="tab.view"
      type="button"
      role="tab"
      class="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded px-1.5 text-2xs transition-colors hover:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      :class="archiveView === tab.view ? 'bg-accent/60 text-foreground' : 'text-muted-foreground'"
      :title="tab.label"
      :aria-label="tab.label"
      :aria-selected="archiveView === tab.view"
      :aria-controls="archiveView === tab.view ? `${uid}-history-panel` : undefined"
      :tabindex="archiveView === tab.view ? 0 : -1"
      @click="archiveView = tab.view"
    >
      <component :is="tab.icon" class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span class="font-mono">{{ archiveTabCounts[tab.view] }}</span>
    </button>
  </div>
</template>
