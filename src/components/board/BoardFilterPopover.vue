<script setup lang="ts">
// "Filter" in the board header (UR-61): which columns the board shows. "No flag"
// first, then one group per source (shared, each Project) with its flags indented
// under a pill label. Ticks are a draft until "Apply"; "Undo changes" puts the draft
// back. Clicking outside or Esc with a changed draft asks first (Cancel keeps the
// popover open · Discard · Apply). Groups and the flags inside a group are dragged by
// their grip to set the column order (UR-62); "No flag" stays first. The rules live
// in lib/boardFilter.
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { CircleDashed, GripVertical, ListFilter, Undo2 } from 'lucide-vue-next'
import { Button, Checkbox } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { useDragSort } from '@/composables/useDragSort'
import { keyboardMove, moveId } from '@/lib/flagEditor'
import { announce, clearAnnouncement } from '@/lib/liveAnnounce'
import { flagLabel, type SessionFlag } from '@/lib/sessionFlags'
import { projectColor, swatchClass } from '@/lib/projectAppearance'
import { NO_FLAG_COLUMN } from '@/lib/flagBoard'
import { reorderFlags, reorderGroups, sameFilter, toggleColumn, SHARED_GROUP, type BoardFilter } from '@/lib/boardFilter'

const props = defineProps<{
  /** The filter the board shows now. */
  filter: BoardFilter
  flags: SessionFlag[]
  projects: { id: string; name: string; color: string | null }[]
  /** Columns on, shown on the button; null when the filter is the default. */
  badge: number | null
}>()

const emit = defineEmits<{ apply: [filter: BoardFilter] }>()
const open = defineModel<boolean>('open', { default: false })

const { t } = useI18n()
const { choose } = useConfirm()

const clone = (f: BoardFilter): BoardFilter => JSON.parse(JSON.stringify(f))
const draft = ref<BoardFilter>(clone(props.filter))
watch(open, (isOpen) => { if (isOpen) draft.value = clone(props.filter) })
const dirty = computed(() => !sameFilter(draft.value, props.filter))
const isOn = (id: string) => draft.value.on.includes(id)

const flagMap = computed(() => new Map(props.flags.map((f) => [f.id, f])))
const groups = computed(() =>
  draft.value.groups
    .map((id) => {
      const project = props.projects.find((p) => p.id === id)
      return {
        id,
        name: id === SHARED_GROUP ? t('board.filter.shared') : (project?.name ?? id),
        dot: id === SHARED_GROUP ? 'bg-muted-foreground' : swatchClass(projectColor(project?.color) ?? 'primary'),
        flags: (draft.value.flags[id] ?? []).map((f) => flagMap.value.get(f)).filter((f): f is SessionFlag => !!f),
      }
    })
    .filter((g) => g.flags.length),
)

function toggle(id: string) {
  draft.value = toggleColumn(draft.value, id)
}

function revert() {
  draft.value = clone(props.filter)
}

function apply() {
  emit('apply', clone(draft.value))
  open.value = false
}

// ---- Reorder (UR-62): a group by its pill's grip, a flag inside its own group -------

const groupList = ref<HTMLElement | null>(null)
const groupDrag = useDragSort({
  container: groupList,
  itemSelector: '[data-group-index]',
  onDrop: (from, to) => { draft.value = reorderGroups(draft.value, moveId(groups.value.map((g) => g.id), from, to)) },
})
// One flag drag at a time: its list is the group the grip sits in.
const flagList = ref<HTMLElement | null>(null)
const flagGroup = ref<string | null>(null)
const flagDrag = useDragSort({
  container: flagList,
  itemSelector: '[data-flag-index]',
  onDrop: (from, to) => {
    const g = groups.value.find((x) => x.id === flagGroup.value)
    if (g) draft.value = reorderFlags(draft.value, g.id, moveId(g.flags.map((f) => f.id), from, to))
  },
})

function startGroupDrag(index: number, e: PointerEvent) {
  groupDrag.start(index, e)
  forgetDragClick()
}

function startFlagDrag(group: string, index: number, e: PointerEvent) {
  flagList.value = (e.currentTarget as HTMLElement).closest('ul')
  flagGroup.value = group
  flagDrag.start(index, e)
  forgetDragClick()
}

const isLiftedFlag = (group: string, index: number) => flagGroup.value === group && flagDrag.dragFrom.value === index
const flagStyle = (group: string, index: number) => (flagGroup.value === group ? flagDrag.itemStyle(index) : undefined)

// A drag ends with a click on what is under the pointer: it must not tick that row.
function onListClick(e: MouseEvent) {
  if (groupDrag.clickWasDrag() || flagDrag.clickWasDrag()) e.preventDefault()
}
// Released off the list, that click never comes here: drop the mark once it had its chance.
function forgetDragClick() {
  window.addEventListener('pointerup', () => setTimeout(() => { groupDrag.clickWasDrag(); flagDrag.clickWasDrag() }), { once: true })
}

/** Where the dragged item would land: the top of the slot it takes (resting layout, so transforms do not count). */
function dropLine(list: HTMLElement | null, selector: string, from: number | null, to: number | null): number | null {
  if (!list || from === null || to === null || from === to) return null
  const el = list.querySelectorAll<HTMLElement>(selector)[to]
  return el ? (to < from ? el.offsetTop : el.offsetTop + el.offsetHeight) - 1 : null
}
const groupLine = computed(() => dropLine(groupList.value, '[data-group-index]', groupDrag.dragFrom.value, groupDrag.dragTo.value))
const flagLine = computed(() => dropLine(flagList.value, '[data-flag-index]', flagDrag.dragFrom.value, flagDrag.dragTo.value))

// The keyboard path of the same reorder: ↑ / ↓ on a focused grip moves it one slot in the draft.
const moveNotice = ref('')
const arrowDir = (e: KeyboardEvent): -1 | 1 | null => (e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : null)

function onGroupKey(e: KeyboardEvent, index: number) {
  // A button to assistive tech, but Space has nothing to do: it must not scroll the list.
  if (e.key === ' ') {
    e.preventDefault()
    return
  }
  const dir = arrowDir(e)
  if (dir === null || groupDrag.isDragging.value) return
  e.preventDefault()
  const ids = groups.value.map((g) => g.id)
  const to = keyboardMove(ids, index, dir)
  if (to === index) return
  const name = groups.value[index].name
  draft.value = reorderGroups(draft.value, moveId(ids, index, to))
  afterKeyMove(`group:${ids[index]}`, name, to, ids.length)
}

function onFlagKey(e: KeyboardEvent, group: string, index: number) {
  if (e.key === ' ') {
    e.preventDefault()
    return
  }
  const dir = arrowDir(e)
  const g = groups.value.find((x) => x.id === group)
  if (dir === null || !g || flagDrag.isDragging.value) return
  e.preventDefault()
  const ids = g.flags.map((f) => f.id)
  const to = keyboardMove(ids, index, dir)
  if (to === index) return
  const name = flagLabel(g.flags[index])
  draft.value = reorderFlags(draft.value, group, moveId(ids, index, to))
  afterKeyMove(`flag:${ids[index]}`, name, to, ids.length)
}

function afterKeyMove(handle: string, name: string, to: number, total: number) {
  announce(moveNotice, t('board.filter.moved', { name, pos: to + 1, total }))
  // Vue moves the keyed rows, which can drop focus: put it back on the moved grip.
  void nextTick(() => panel.value?.querySelector<HTMLElement>(`[data-reorder="${CSS.escape(handle)}"]`)?.focus())
}

// While the confirm box is up, clicks and Esc belong to it.
const confirming = ref(false)

async function requestClose() {
  if (confirming.value) return
  if (!dirty.value) {
    open.value = false
    return
  }
  confirming.value = true
  const choice = await choose({
    title: t('board.filter.confirmTitle'),
    message: t('board.filter.confirmBody'),
    altLabel: t('board.filter.discard'),
    confirmLabel: t('board.filter.apply'),
    variant: 'primary',
  })
  confirming.value = false
  if (choice === 'confirm') apply()
  else if (choice === 'alt') open.value = false
}

function toggleOpen() {
  if (open.value) void requestClose()
  else open.value = true
}

const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => { if (open.value) void requestClose() })
usePopoverFocus(open, wrap, panel)

// Esc in the capture phase, as useEscapeClose, but it asks first; the confirm box handles its own Esc.
function onKey(e: KeyboardEvent) {
  if (e.key !== 'Escape' || confirming.value) return
  e.stopPropagation()
  void requestClose()
}
watch(open, (v) => {
  if (v) window.addEventListener('keydown', onKey, true)
  else {
    window.removeEventListener('keydown', onKey, true)
    // The live region goes with the panel: an old notice must not come back on reopen.
    clearAnnouncement(moveNotice)
  }
})
onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKey, true)
  clearAnnouncement(moveNotice)
})

const ROW = 'flex h-8 cursor-pointer items-center gap-2 rounded pr-2 hover:bg-accent'
</script>

<template>
  <div ref="wrap" class="relative shrink-0">
    <button
      type="button"
      class="inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md border border-input px-2.5 text-sm text-foreground transition-colors hover:bg-accent focus:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      :class="open ? 'bg-accent' : 'bg-card'"
      :title="t('board.filter.tooltip')"
      aria-haspopup="dialog"
      :aria-expanded="open"
      @click="toggleOpen"
    >
      <ListFilter class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      {{ t('board.filter.button') }}
      <span v-if="badge !== null" class="rounded-full bg-primary/12 px-1.5 text-2xs font-medium text-primary">{{ badge }}</span>
    </button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('board.filter.button')"
      class="absolute left-0 top-full z-50 mt-1.5 w-[280px] max-w-[calc(100vw-2rem)] overflow-hidden rounded-md border border-popover-border bg-popover text-sm shadow-lg shadow-black/20"
    >
      <div class="relative max-h-[420px] overflow-y-auto px-1 pb-1" @click.capture="onListClick">
        <ul class="pt-1">
          <li>
            <label :class="ROW" class="pl-0.5">
              <span class="w-3.5 shrink-0" aria-hidden="true" />
              <Checkbox :model-value="isOn(NO_FLAG_COLUMN)" :label="t('board.column.none')" @update:model-value="toggle(NO_FLAG_COLUMN)" />
              <CircleDashed class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <span class="min-w-0 flex-1 truncate" aria-hidden="true">{{ t('board.column.none') }}</span>
            </label>
          </li>
        </ul>
        <div ref="groupList" class="relative">
          <template v-for="(g, i) in groups" :key="g.id">
            <div v-if="i" class="my-1 h-px bg-border" />
            <section
              :data-group-index="i"
              :data-filter-group="g.id"
              class="rounded-md"
              :class="groupDrag.dragFrom.value === i && 'bg-popover shadow-lg shadow-black/25 ring-1 ring-border'"
              :style="groupDrag.itemStyle(i)"
            >
              <div class="group flex items-center gap-1 pb-1 pl-0.5 pt-2">
                <span
                  class="cursor-grab touch-none rounded-sm focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
                  tabindex="0"
                  role="button"
                  :data-reorder="`group:${g.id}`"
                  :title="t('board.filter.dragGroup')"
                  :aria-label="t('board.filter.reorderGroup', { name: g.name })"
                  @pointerdown="startGroupDrag(i, $event)"
                  @keydown="onGroupKey($event, i)"
                >
                  <GripVertical class="h-3.5 w-3.5 text-muted-foreground/50 group-hover:text-muted-foreground" aria-hidden="true" />
                </span>
                <span class="inline-flex h-6 min-w-0 items-center gap-1.5 rounded-full bg-muted px-2.5 text-2xs text-muted-foreground">
                  <span class="h-2 w-2 shrink-0 rounded-full" :class="g.dot" aria-hidden="true" />
                  <span class="truncate">{{ g.name }}</span>
                </span>
              </div>
              <ul class="relative">
                <li v-for="(f, j) in g.flags" :key="f.id" :data-flag-index="j" :style="flagStyle(g.id, j)">
                  <label :class="[ROW, isLiftedFlag(g.id, j) && 'bg-popover shadow-lg shadow-black/20 ring-1 ring-border']" class="group pl-5">
                    <span
                      class="cursor-grab touch-none rounded-sm focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
                      tabindex="0"
                      role="button"
                      :data-reorder="`flag:${f.id}`"
                      :title="t('board.filter.drag')"
                      :aria-label="t('board.filter.reorderFlag', { name: flagLabel(f) })"
                      @pointerdown="startFlagDrag(g.id, j, $event)"
                      @click.prevent
                      @keydown="onFlagKey($event, g.id, j)"
                    >
                      <GripVertical class="h-3.5 w-3.5 text-muted-foreground/50 group-hover:text-muted-foreground" aria-hidden="true" />
                    </span>
                    <Checkbox :model-value="isOn(f.id)" :label="flagLabel(f)" @update:model-value="toggle(f.id)" />
                    <span class="h-2.5 w-2.5 shrink-0 rounded-full" :class="swatchClass(f.color)" aria-hidden="true" />
                    <span class="min-w-0 flex-1 truncate" aria-hidden="true">{{ flagLabel(f) }}</span>
                  </label>
                </li>
                <li v-if="flagGroup === g.id && flagLine !== null" class="pointer-events-none absolute inset-x-2 h-0.5 rounded-full bg-primary" :style="{ top: `${flagLine}px` }" aria-hidden="true" />
              </ul>
            </section>
          </template>
          <div v-if="groupLine !== null" class="pointer-events-none absolute inset-x-2 h-0.5 rounded-full bg-primary" :style="{ top: `${groupLine}px` }" aria-hidden="true" />
        </div>
      </div>
      <div class="flex items-center justify-between gap-2 border-t border-border p-1.5">
        <Button variant="ghost" size="xs" :disabled="!dirty" @click="revert">
          <Undo2 class="h-3.5 w-3.5" />{{ t('board.filter.revert') }}
        </Button>
        <Button size="xs" :disabled="!dirty" @click="apply">{{ t('board.filter.apply') }}</Button>
      </div>
      <p class="sr-only" role="status" aria-live="polite" aria-atomic="true">{{ moveNotice }}</p>
    </div>
  </div>
</template>
