<script setup lang="ts">
// The Schedules screen's two tabs, "Schedules & settings" and "Run history". A real
// tablist like the Trash's: only the selected tab is in the Tab order, ← → move and select.
import { nextTick } from 'vue'
import { useI18n } from 'vue-i18n'
import type { SchedulesTab } from '@/lib/scheduleView'

const selected = defineModel<SchedulesTab>({ required: true })

const { t } = useI18n()
const TABS: readonly SchedulesTab[] = ['config', 'history']

function select(tab: SchedulesTab, focus = false) {
  selected.value = tab
  if (focus) void nextTick(() => document.getElementById(`schedules-tab-${tab}`)?.focus())
}

function onKeydown(e: KeyboardEvent, tab: SchedulesTab) {
  if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return
  e.preventDefault()
  const i = TABS.indexOf(tab)
  select(TABS[(i + (e.key === 'ArrowRight' ? 1 : -1) + TABS.length) % TABS.length], true)
}
</script>

<template>
  <div role="tablist" :aria-label="t('schedules.tabs.label')" class="flex shrink-0 gap-1 overflow-x-auto border-b border-border px-6 py-1.5">
    <button
      v-for="tab in TABS"
      :id="`schedules-tab-${tab}`"
      :key="tab"
      type="button"
      role="tab"
      class="inline-flex h-7 shrink-0 cursor-pointer items-center whitespace-nowrap rounded-sm px-2.5 text-sm transition-colors hover:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      :class="selected === tab ? 'bg-accent/60 text-foreground' : 'text-muted-foreground'"
      :aria-selected="selected === tab"
      :aria-controls="selected === tab ? `schedules-panel-${tab}` : undefined"
      :tabindex="selected === tab ? 0 : -1"
      @click="select(tab)"
      @keydown="onKeydown($event, tab)"
    >
      {{ t(`schedules.tabs.${tab}`) }}
    </button>
  </div>
</template>
