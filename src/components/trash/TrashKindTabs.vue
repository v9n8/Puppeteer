<script setup lang="ts">
// Trash tabs, one per data kind, each with its count. A real tablist: only the
// selected tab is in the Tab order, ← → move to and select the next tab
// (wrapping). The row scrolls by itself on narrow windows, never the page.
import { nextTick, onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { TRASH_TABS, type TrashTab, type TrashTabCounts } from '@/lib/trashTabs'

defineProps<{
  counts: TrashTabCounts
}>()
const selected = defineModel<TrashTab>({ required: true })

const { t } = useI18n()

function tabEl(tab: TrashTab): HTMLElement | null {
  return document.getElementById(`trash-tab-${tab}`)
}

function reveal(tab: TrashTab, focus = false) {
  const el = tabEl(tab)
  if (focus) el?.focus()
  el?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
}

function select(tab: TrashTab, focus = false) {
  selected.value = tab
  void nextTick(() => reveal(tab, focus))
}

// A remembered tab (e.g. Configuration) can sit past the edge of a narrow strip.
onMounted(() => reveal(selected.value))

function onKeydown(e: KeyboardEvent, tab: TrashTab) {
  if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return
  e.preventDefault()
  const i = TRASH_TABS.indexOf(tab)
  const n = TRASH_TABS.length
  select(TRASH_TABS[(i + (e.key === 'ArrowRight' ? 1 : -1) + n) % n], true)
}

function ariaLabel(tab: TrashTab, count: number | null): string {
  const label = t(`trash.tab.${tab}`)
  return count === null ? label : t('trash.tab.withCount', { label, count }, count)
}
</script>

<template>
  <div role="tablist" :aria-label="t('trash.tab.label')" class="flex gap-1 overflow-x-auto border-b border-border px-6 py-1.5">
    <button
      v-for="tab in TRASH_TABS"
      :id="`trash-tab-${tab}`"
      :key="tab"
      type="button"
      role="tab"
      class="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1.5 whitespace-nowrap rounded-sm px-2.5 text-sm transition-colors hover:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      :class="selected === tab ? 'bg-accent/60 text-foreground' : 'text-muted-foreground'"
      :aria-selected="selected === tab"
      :aria-controls="selected === tab ? `trash-panel-${tab}` : undefined"
      :aria-label="ariaLabel(tab, counts[tab])"
      :tabindex="selected === tab ? 0 : -1"
      @click="select(tab)"
      @keydown="onKeydown($event, tab)"
    >
      {{ t(`trash.tab.${tab}`) }}
      <span
        v-if="counts[tab] !== null"
        class="font-mono text-xs"
        :class="counts[tab] === 0 && 'text-muted-foreground/60'"
        aria-hidden="true"
      >{{ counts[tab] }}</span>
    </button>
  </div>
</template>
