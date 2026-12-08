<script setup lang="ts">
// The Notes list's view menu: Sort by, Group by and the status order (used by both
// the status groups and the status sort) with up / down and "Reset to default".
// Popover as PrInboxDisplayPopover: hand-rolled, closed by a click outside or Esc.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { ArrowDownUp, Check, ChevronDown, ChevronUp } from 'lucide-vue-next'
import { Button, DropdownLabel } from '@/components/ui'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { DEFAULT_STATUS_ORDER, moveStatus, type GroupKey, type SortKey, type StatusKey } from '@/lib/noteListView'

defineProps<{
  /** Drag to reorder is on (Manual sort, one kind, no groups). */
  canDrag: boolean
}>()

const sort = defineModel<SortKey>('sort', { required: true })
const group = defineModel<GroupKey>('group', { required: true })
const statusOrder = defineModel<StatusKey[]>('statusOrder', { required: true })

const { t } = useI18n()

const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => (open.value = false))
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

const SORTS: SortKey[] = ['deadline', 'priority', 'status', 'updated', 'created', 'manual']
const GROUPS: GroupKey[] = ['status', 'project', 'deadline', 'none']

const title = computed(() => `${t('noteList.sortBy')} · ${t('noteList.groupBy')}`)
const isDefaultOrder = computed(() => statusOrder.value.join() === DEFAULT_STATUS_ORDER.join())

function move(key: StatusKey, delta: -1 | 1) {
  statusOrder.value = moveStatus(statusOrder.value, key, delta)
}

const optionClass =
  'flex w-full cursor-pointer items-center gap-2 rounded-md px-1.5 py-1 text-left text-xs transition-colors hover:bg-accent/60'
</script>

<template>
  <div ref="wrap" class="relative shrink-0">
    <Button
      variant="outline"
      size="icon-sm"
      :class="open ? 'bg-accent text-foreground' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :title="title"
      :aria-label="title"
      @click="open = !open"
    >
      <ArrowDownUp class="h-3 w-3" />
    </Button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="title"
      class="absolute right-0 top-full z-50 mt-2 max-h-[70vh] w-64 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border border-border/60 bg-popover p-3 shadow-xl shadow-black/30"
    >
      <section class="mb-3">
        <DropdownLabel class="mb-1.5">{{ t('noteList.sortBy') }}</DropdownLabel>
        <div class="grid grid-cols-2 gap-x-1" role="radiogroup" :aria-label="t('noteList.sortBy')">
          <button
            v-for="s in SORTS"
            :key="s"
            type="button"
            role="radio"
            :aria-checked="sort === s"
            :class="[optionClass, sort === s ? 'font-medium text-foreground' : 'text-muted-foreground']"
            @click="sort = s"
          >
            <span class="min-w-0 flex-1 truncate">{{ t(`noteList.sort.${s}`) }}</span>
            <Check v-if="sort === s" class="h-3.5 w-3.5 shrink-0 text-primary" />
          </button>
        </div>
        <p v-if="sort === 'manual' && !canDrag" class="mt-1.5 px-1.5 text-2xs text-muted-foreground">
          {{ t('noteList.dragOff') }}
        </p>
      </section>

      <section class="mb-3">
        <DropdownLabel class="mb-1.5">{{ t('noteList.groupBy') }}</DropdownLabel>
        <div class="grid grid-cols-2 gap-x-1" role="radiogroup" :aria-label="t('noteList.groupBy')">
          <button
            v-for="g in GROUPS"
            :key="g"
            type="button"
            role="radio"
            :aria-checked="group === g"
            :class="[optionClass, group === g ? 'font-medium text-foreground' : 'text-muted-foreground']"
            @click="group = g"
          >
            <span class="min-w-0 flex-1 truncate">{{ t(`noteList.group.${g}`) }}</span>
            <Check v-if="group === g" class="h-3.5 w-3.5 shrink-0 text-primary" />
          </button>
        </div>
      </section>

      <section class="border-t border-border/60 pt-3">
        <DropdownLabel class="mb-1.5">{{ t('noteList.statusOrder') }}</DropdownLabel>
        <ol class="space-y-0.5">
          <li
            v-for="(key, i) in statusOrder"
            :key="key"
            class="flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs"
          >
            <span class="w-4 shrink-0 tabular-nums text-muted-foreground">{{ i + 1 }}</span>
            <span class="min-w-0 flex-1 truncate">{{ t(`noteFields.statuses.${key}`) }}</span>
            <Button
              variant="ghost"
              size="icon-xs"
              :disabled="i === 0"
              :title="t('noteList.moveUp')"
              :aria-label="t('noteList.moveUp')"
              @click="move(key, -1)"
            >
              <ChevronUp class="h-3 w-3" />
            </Button>
            <Button
              variant="ghost"
              size="icon-xs"
              :disabled="i === statusOrder.length - 1"
              :title="t('noteList.moveDown')"
              :aria-label="t('noteList.moveDown')"
              @click="move(key, 1)"
            >
              <ChevronDown class="h-3 w-3" />
            </Button>
          </li>
        </ol>
        <Button
          variant="ghost"
          size="xs"
          class="mt-1.5"
          :disabled="isDefaultOrder"
          @click="statusOrder = [...DEFAULT_STATUS_ORDER]"
        >
          {{ t('noteList.resetOrder') }}
        </Button>
      </section>
    </div>
  </div>
</template>
