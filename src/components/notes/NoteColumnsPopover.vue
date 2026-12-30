<script setup lang="ts">
// "Columns" in the Notes toolbar while the Table shows (components/notes/NotesBrowser):
// a popover listing every column — tick to show or hide (Title always shows), drag by the
// pointer to reorder (useDragSort) — and the same Reset / Set as default / Clear my
// default as the rail (composables/useSavedDefault; the default is kept in localStorage).
// A hand-rolled popover like prInbox/PrInboxDisplayPopover: clicks inside keep it open.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { Columns3, GripVertical, Pin, RotateCcw } from 'lucide-vue-next'
import { Button, Checkbox, DropdownLabel } from '@/components/ui'
import { useDragSort } from '@/composables/useDragSort'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { useSavedDefault } from '@/composables/useSavedDefault'
import { useToast } from '@/composables/useToast'
import { viewStorage } from '@/composables/useNoteListView'
import {
  COLUMNS_DEFAULT_KEY,
  FACTORY_COLUMNS,
  moveColumn,
  normalizeColumns,
  readColumns,
  sameColumns,
  setColumnShown,
  writeColumns,
  type TableColumns,
} from '@/lib/noteViews'

const columns = defineModel<TableColumns>({ required: true })

const { t } = useI18n()
const { toast } = useToast()

const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => { open.value = false })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

const saved = useSavedDefault<TableColumns>({
  factory: FACTORY_COLUMNS,
  current: computed(() => normalizeColumns(columns.value)),
  read: () => readColumns(viewStorage(), COLUMNS_DEFAULT_KEY),
  write: (v) => writeColumns(viewStorage(), COLUMNS_DEFAULT_KEY, v),
  same: sameColumns,
  apply: (v) => (columns.value = normalizeColumns(v)),
})

function reset() {
  saved.reset()
  toast.success(t('noteList.rail.restored'))
}

function save() {
  saved.save()
  toast.success(t('noteList.rail.saved'))
}

function forget() {
  saved.forget()
  toast.success(t('noteList.rail.forgotten'))
}

const list = ref<HTMLElement | null>(null)
const drag = useDragSort({
  container: list,
  onDrop: (from, to) => {
    const order = columns.value.order
    columns.value = moveColumn(columns.value, order[from], order[to])
  },
})

/** The click that ends a drag must not tick the box under the pointer. */
function onItemClick(e: MouseEvent) {
  if (!drag.clickWasDrag()) return
  e.preventDefault()
  e.stopPropagation()
}
</script>

<template>
  <div ref="wrap" class="relative shrink-0">
    <Button
      variant="outline"
      size="sm"
      :class="open ? 'bg-accent text-foreground' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      @click="open = !open"
    >
      <Columns3 class="h-3.5 w-3.5" />
      {{ t('noteList.table.columns') }}
    </Button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('noteList.table.visible')"
      class="absolute right-0 top-full z-50 mt-1.5 w-64 max-w-[calc(100vw-2rem)] rounded-lg border border-popover-border bg-popover p-2 shadow-xl shadow-black/30"
    >
      <DropdownLabel class="mx-1 mb-1.5">
        {{ t('noteList.table.visible') }} · {{ t('noteList.table.dragHint') }}
      </DropdownLabel>
      <ol ref="list" class="flex flex-col gap-px">
        <li
          v-for="(key, i) in columns.order"
          :key="key"
          :data-drag-index="i"
          class="flex cursor-grab touch-none select-none items-center gap-2 rounded-sm px-1.5 py-1 text-xs hover:bg-accent"
          :style="drag.itemStyle(i)"
          @pointerdown="drag.start(i, $event)"
          @click.capture="onItemClick"
        >
          <GripVertical class="h-3 w-3 shrink-0 text-muted-foreground" aria-hidden="true" />
          <label class="flex min-w-0 flex-1 cursor-pointer items-center gap-2">
            <Checkbox
              :model-value="!columns.hidden.includes(key)"
              :disabled="key === 'title'"
              :label="t(`noteList.table.col.${key}`)"
              @update:model-value="columns = setColumnShown(columns, key, $event)"
            />
            <span class="min-w-0 flex-1 truncate" aria-hidden="true">{{ t(`noteList.table.col.${key}`) }}</span>
          </label>
          <span v-if="key === 'title'" class="shrink-0 text-2xs text-muted-foreground">{{ t('noteList.table.alwaysShown') }}</span>
        </li>
      </ol>
      <div class="mt-2 flex flex-col gap-1.5 border-t border-border pt-2">
        <div class="grid grid-cols-2 gap-1.5">
          <Button variant="outline" size="xs" :disabled="!saved.buttons.value.canReset" @click="reset">
            <RotateCcw class="h-3 w-3" />
            {{ t('noteList.rail.reset') }}
          </Button>
          <Button variant="outline" size="xs" :disabled="!saved.buttons.value.canSave" @click="save">
            <Pin class="h-3 w-3" />
            {{ t('noteList.rail.setDefault') }}
          </Button>
        </div>
        <button
          v-if="saved.buttons.value.canForget"
          type="button"
          class="cursor-pointer self-start text-left text-2xs text-muted-foreground underline underline-offset-2 hover:text-foreground"
          @click="forget"
        >
          {{ t('noteList.rail.forget') }}
        </button>
      </div>
    </div>
  </div>
</template>
