<script setup lang="ts">
// The status order in the Notes rail, used by both the status groups and the status
// sort: drag a row by the pointer (useDragSort — the webview swallows HTML5 drag), or
// focus it and press ↑ / ↓. The change takes effect at once.
import { nextTick, onBeforeUnmount, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { GripVertical } from 'lucide-vue-next'
import { useDragSort } from '@/composables/useDragSort'
import { moveId } from '@/lib/flagEditor'
import { announce, clearAnnouncement } from '@/lib/liveAnnounce'
import { moveStatus, normalizeStatusOrder, type StatusKey } from '@/lib/noteListView'

const statusOrder = defineModel<StatusKey[]>({ required: true })

const { t } = useI18n()

const list = ref<HTMLElement | null>(null)
const drag = useDragSort({
  container: list,
  onDrop: (from, to) => (statusOrder.value = normalizeStatusOrder(moveId(statusOrder.value, from, to))),
})

// A screen reader hears where the row landed; at either end nothing moves and nothing is said.
const moveNotice = ref('')
onBeforeUnmount(() => clearAnnouncement(moveNotice))

function onKey(e: KeyboardEvent, key: StatusKey) {
  if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
  e.preventDefault()
  const next = moveStatus(statusOrder.value, key, e.key === 'ArrowUp' ? -1 : 1)
  if (next.join() === statusOrder.value.join()) return
  statusOrder.value = next
  const status = t(`noteFields.statuses.${key}`)
  announce(moveNotice, t('noteList.rail.orderMoved', { status, pos: next.indexOf(key) + 1, total: next.length }))
  // Vue can re-insert the moved row, which drops focus: put it back on that row.
  void nextTick(() => list.value?.querySelector<HTMLElement>(`[data-drag-index="${next.indexOf(key)}"]`)?.focus())
}
</script>

<template>
  <div>
    <ol ref="list" class="flex flex-col gap-px" :aria-label="t('noteList.statusOrder')">
      <li
        v-for="(key, i) in statusOrder"
        :key="key"
        :data-drag-index="i"
        tabindex="0"
        class="flex cursor-grab touch-none select-none items-center gap-1.5 rounded-sm px-1.5 py-1 text-xs hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        :title="t('noteList.rail.orderHint')"
        :style="drag.itemStyle(i)"
        @pointerdown="drag.start(i, $event)"
        @keydown="onKey($event, key)"
      >
        <GripVertical class="h-3 w-3 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span class="w-3.5 shrink-0 tabular-nums text-muted-foreground">{{ i + 1 }}</span>
        <span class="min-w-0 flex-1 truncate">{{ t(`noteFields.statuses.${key}`) }}</span>
      </li>
    </ol>
    <p class="sr-only" role="status" aria-live="polite" aria-atomic="true">{{ moveNotice }}</p>
  </div>
</template>
