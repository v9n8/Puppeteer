<script setup lang="ts">
// Command palette (⌘K / Ctrl+K by default, prop `app.command_palette`), main
// window only. Lists what usePaletteItems offers, laid out by the user's config
// (pinned first, then the groups in their order) and filtered by
// lib/commandPalette's accent-insensitive fuzzy search. Pin / hide act on the
// item's id.
//
// With text typed, a last row searches it in every session (Search sessions,
// ⌘⇧F). Opened by the View menu item `view.commandPalette`, whose shortcut is in the
// keymap (lib/keymap) and fired by the OS. Without the native menu (a browser)
// the same shortcut is caught here instead.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { EyeOff, Pin, PinOff, Search } from 'lucide-vue-next'
import { DropdownLabel, Modal } from '@/components/ui'
import { IS_MAC, effectiveKeymap, hasNativeMenu, menuAccelerator, registerMenuAction } from '@/lib/appMenu'
import { hideItem, paletteSections, searchAllSection, togglePinned } from '@/lib/commandPalette'
import { PALETTE_ACTION, formatAccelerator, matchesAccelerator } from '@/lib/keymap'
import { listboxOptionId, pointerTracker, type PointerPoint } from '@/lib/composerListbox'
import { useFeaturesStore } from '@/stores/features'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useCommandPaletteStore } from '@/stores/commandPalette'
import { usePaletteItems, type PaletteCommand } from '@/composables/usePaletteItems'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { logIgnored, logNavError } from '@/lib/globalErrors'

const { t } = useI18n()
const router = useRouter()
const features = useFeaturesStore()
const appSettings = useAppSettingsStore()
const palette = useCommandPaletteStore()
const { items } = usePaletteItems()
const { toastError } = useFeatureErrorToast()

const open = ref(false)
const query = ref('')
const active = ref(0)
const inputEl = ref<HTMLInputElement | null>(null)
const rowEls = ref<HTMLElement[]>([])

const sections = computed(() => paletteSections(items.value, palette.config, features.tree, query.value))
const SEARCH_ACTION = 'go./search'
const searchSection = computed(() => searchAllSection(query.value, features.tree))
const searchRow = computed<PaletteCommand | null>(() => {
  const item = searchSection.value?.items[0]
  if (!item) return null
  return {
    id: item.id,
    group: 'nav',
    label: t('palette.searchAll', { q: item.query }),
    icon: Search,
    run: () => openSearch(item.query),
  }
})
const searchShortcut = computed(() => {
  const accel = effectiveKeymap().get(SEARCH_ACTION)
  return accel ? formatAccelerator(accel, IS_MAC) : ''
})
// Menu-backed rows (`window.openWindows`, `file.newSession`…) share their id with the keymap action.
function rowShortcut(id: string): string {
  const accel = effectiveKeymap().get(id)
  return accel ? formatAccelerator(accel, IS_MAC) : ''
}
// Rows in screen order, for ↑ ↓ across sections; the search row is last.
const rows = computed(() => [...sections.value.flatMap((s) => s.items), ...(searchRow.value ? [searchRow.value] : [])])
const pinned = computed(() => new Set(palette.config.pinned))
// Focus stays in the input, so it points screen readers at the list and its highlighted row.
const listId = useId()
const activeDescendant = computed(() =>
  rows.value.length && active.value >= 0 && active.value < rows.value.length
    ? listboxOptionId(listId, active.value)
    : undefined,
)

function rowIndex(item: PaletteCommand): number {
  return rows.value.indexOf(item)
}
// An option's name: its text (label + detail, e.g. the session's project) and its badge
// (Off / Archived), not the shortcut or the pin / hide buttons inside the row.
function rowNameIds(item: PaletteCommand): string {
  const i = rowIndex(item)
  return item.badge ? `${listId}-lbl${i} ${listId}-badge${i}` : `${listId}-lbl${i}`
}

// A list scrolling under a still pointer gets a mousemove too (the engines' fake move, at the
// last pointer position): only a real move takes the highlight from the keyboard row. Every move
// is recorded, also where the pointer rests off the rows; the window listener is bubble phase,
// so a row (target phase) compares before the window records the move.
const pointer = pointerTracker()
const pointerAt = (e: MouseEvent): PointerPoint => ({ x: e.clientX, y: e.clientY })
function pointerMovedOn(e: MouseEvent): boolean {
  return pointer.moved(pointerAt(e))
}
function recordPointer(e: MouseEvent) {
  pointer.record(pointerAt(e))
}
function hoverRow(e: MouseEvent, i: number) {
  if (pointerMovedOn(e)) active.value = i
}

function openSearch(q: string) {
  router.push({ path: '/search', query: { q } }).catch((err) => logNavError('commandPalette.search', err))
}

// While open, the Search sessions shortcut takes the typed text along.
let unbindSearchAction: (() => void) | null = null
function searchTyped() {
  close()
  const q = query.value.trim()
  if (q) openSearch(q)
  else router.push('/search').catch((err) => logNavError('commandPalette.searchPage', err))
}

function show() {
  open.value = true
  unbindSearchAction?.()
  unbindSearchAction = registerMenuAction(SEARCH_ACTION, searchTyped)
  query.value = ''
  active.value = 0
  // The layout may have changed in another window since.
  appSettings.refresh().catch((err) => logIgnored('commandPalette.openRefresh', err))
  nextTick(() => inputEl.value?.focus())
}

function close() {
  open.value = false
  unbindSearchAction?.()
  unbindSearchAction = null
}

function run(item: PaletteCommand | undefined) {
  if (!item) return
  close()
  void Promise.resolve(item.run()).catch((e) => toastError(e, { summary: t('errors.palette.runFailed') }))
}

async function saveConfig(next: Parameters<typeof palette.save>[0]) {
  try {
    await palette.save(next)
  } catch (e) {
    toastError(e, { summary: t('errors.palette.saveFailed') })
  }
  inputEl.value?.focus()
}

function onInputKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  const n = rows.value.length
  if (e.key === 'ArrowDown' && n) {
    e.preventDefault()
    active.value = (active.value + 1) % n
  } else if (e.key === 'ArrowUp' && n) {
    e.preventDefault()
    active.value = (active.value - 1 + n) % n
  } else if (e.key === 'Enter') {
    e.preventDefault()
    run(rows.value[active.value])
  }
}

function toggle() {
  if (open.value) {
    close()
    return
  }
  // Not over another dialog: it owns the keyboard.
  if (document.querySelector('.ui-backdrop')) return
  show()
}

// With the native menu its accelerator fires instead: handling the key here
// too would open and close the palette on one press.
function onKeydown(e: KeyboardEvent) {
  if (hasNativeMenu() || e.defaultPrevented || e.isComposing) return
  const searchAccel = menuAccelerator(SEARCH_ACTION)
  if (open.value && searchAccel && matchesAccelerator(e, searchAccel, IS_MAC)) {
    e.preventDefault()
    searchTyped()
    return
  }
  const accel = menuAccelerator(PALETTE_ACTION)
  if (!accel || !matchesAccelerator(e, accel, IS_MAC)) return
  e.preventDefault()
  toggle()
}

watch(query, () => {
  active.value = 0
})
watch(rows, (list) => {
  if (active.value >= list.length) active.value = Math.max(0, list.length - 1)
})
watch(active, (i) => {
  rowEls.value[i]?.scrollIntoView({ block: 'nearest' })
})

let unbindMenuAction: (() => void) | null = null
onMounted(() => {
  unbindMenuAction = registerMenuAction(PALETTE_ACTION, toggle)
  window.addEventListener('keydown', onKeydown)
  window.addEventListener('mousemove', recordPointer, { passive: true })
})
onBeforeUnmount(() => {
  unbindMenuAction?.()
  unbindSearchAction?.()
  window.removeEventListener('keydown', onKeydown)
  window.removeEventListener('mousemove', recordPointer)
})
</script>

<template>
  <Modal :open="open" size="wide" hide-header :aria-label="t('palette.settings.title')" @close="close">
    <div class="flex max-h-[70vh] flex-col">
      <div class="flex h-12 items-center gap-2.5 border-b border-border px-3.5 text-muted-foreground">
        <Search
          class="pointer-events-none h-4 w-4 shrink-0 text-muted-foreground"
        />
        <input
          ref="inputEl"
          v-model="query"
          type="text"
          class="h-full min-w-0 flex-1 bg-transparent text-sm text-foreground outline-none placeholder:text-muted-foreground"
          :placeholder="t('palette.placeholder')"
          :aria-label="t('palette.placeholder')"
          role="combobox"
          :aria-expanded="rows.length > 0"
          aria-haspopup="listbox"
          aria-autocomplete="list"
          :aria-controls="rows.length ? listId : undefined"
          :aria-activedescendant="activeDescendant"
          @keydown="onInputKeydown"
        >
      </div>

      <div class="min-h-0 flex-1 overflow-y-auto p-1.5">
        <p v-if="!rows.length" class="px-3 py-6 text-center text-xs text-muted-foreground">
          {{ t('palette.noResults') }}
        </p>
        <div v-if="rows.length" :id="listId" role="listbox" :aria-label="t('palette.listLabel')">
          <section
            v-for="(section, si) in sections"
            :key="section.id"
            role="group"
            :aria-labelledby="`${listId}-grp${si}`"
            class="mb-1 last:mb-0"
          >
            <DropdownLabel :id="`${listId}-grp${si}`" class="px-2.5 pb-1 pt-2">
              {{ t(`palette.group.${section.id}`) }}
            </DropdownLabel>
            <div
              v-for="item in section.items"
              :id="listboxOptionId(listId, rowIndex(item))"
              :key="item.id"
              :ref="(el) => { if (el) rowEls[rowIndex(item)] = el as HTMLElement }"
              role="option"
              tabindex="-1"
              :aria-selected="active === rowIndex(item)"
              :aria-labelledby="rowNameIds(item)"
              class="group flex cursor-pointer items-center gap-2.5 rounded py-1.5 pl-5 pr-2.5 transition-colors"
              :class="active === rowIndex(item) ? 'bg-accent' : 'hover:bg-accent/60'"
              @mousedown.prevent.left.exact="run(item)"
              @mousemove="hoverRow($event, rowIndex(item))"
            >
              <component :is="item.icon" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <span :id="`${listId}-lbl${rowIndex(item)}`" class="min-w-0 flex-1 truncate text-sm text-popover-foreground">
                {{ item.label }}
                <span v-if="item.detail" class="ml-1.5 text-2xs text-muted-foreground">{{ item.detail }}</span>
              </span>
              <span v-if="item.badge" :id="`${listId}-badge${rowIndex(item)}`" class="shrink-0 rounded-full border border-border px-1.5 text-2xs text-muted-foreground">{{ item.badge }}</span>
              <kbd v-if="!item.off && rowShortcut(item.id)" class="shrink-0 rounded border border-border/70 px-1 font-sans text-2xs text-muted-foreground">{{ rowShortcut(item.id) }}</kbd>
              <button
                type="button"
                class="flex h-6 w-6 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-background hover:text-foreground"
                :class="pinned.has(item.id) || active === rowIndex(item) ? 'visible' : 'invisible group-hover:visible'"
                :title="pinned.has(item.id) ? t('palette.unpin') : t('palette.pin')"
                :aria-label="pinned.has(item.id) ? t('palette.unpin') : t('palette.pin')"
                :tabindex="active === rowIndex(item) ? undefined : -1"
                @mousedown.stop
                @click="saveConfig(togglePinned(palette.config, item.id))"
              >
                <component :is="pinned.has(item.id) ? PinOff : Pin" class="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                class="flex h-6 w-6 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-background hover:text-foreground"
                :class="active === rowIndex(item) ? 'visible' : 'invisible group-hover:visible'"
                :title="t('palette.hide')"
                :aria-label="t('palette.hide')"
                :tabindex="active === rowIndex(item) ? undefined : -1"
                @mousedown.stop
                @click="saveConfig(hideItem(palette.config, item.id))"
              >
                <EyeOff class="h-3.5 w-3.5" />
              </button>
            </div>
          </section>
          <section
            v-if="searchSection && searchRow"
            role="group"
            :aria-labelledby="`${listId}-grpsearch`"
            class="mb-1 last:mb-0"
          >
            <DropdownLabel :id="`${listId}-grpsearch`" class="px-2.5 pb-1 pt-2">
              {{ t('palette.group.search') }}
            </DropdownLabel>
            <div
              :id="listboxOptionId(listId, rowIndex(searchRow))"
              :ref="(el) => { if (el) rowEls[rowIndex(searchRow!)] = el as HTMLElement }"
              role="option"
              tabindex="-1"
              :aria-selected="active === rowIndex(searchRow)"
              :aria-labelledby="`${listId}-lbl${rowIndex(searchRow)}`"
              class="flex cursor-pointer items-center gap-2.5 rounded py-1.5 pl-5 pr-2.5 transition-colors"
              :class="active === rowIndex(searchRow) ? 'bg-accent' : 'hover:bg-accent/60'"
              @mousedown.prevent.left.exact="run(searchRow!)"
              @mousemove="hoverRow($event, rowIndex(searchRow!))"
            >
              <Search class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
              <span :id="`${listId}-lbl${rowIndex(searchRow)}`" class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{{ searchRow.label }}</span>
              <kbd v-if="searchShortcut" class="shrink-0 rounded border border-border/70 px-1 font-sans text-2xs text-muted-foreground">{{ searchShortcut }}</kbd>
            </div>
          </section>
        </div>
      </div>

      <p class="border-t border-border px-3 py-1.5 text-2xs text-muted-foreground">
        {{ t('palette.hint') }}
      </p>
    </div>
  </Modal>
</template>
