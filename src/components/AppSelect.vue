<script setup lang="ts">
import { ref, computed, inject, onMounted, onBeforeUnmount, watch, nextTick, useAttrs, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown, Check, Star } from 'lucide-vue-next'
import { controlHeight, selectOption, selectSize } from './ui/controlStyles'
import DropdownLabel from './ui/DropdownLabel.vue'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { listboxOptionId, pointerTracker, type PointerPoint } from '@/lib/composerListbox'
import { SETTINGS_ROW_LABEL, rowLabelledBy } from '@/lib/settingsRowLabel'
import { fieldLabelledBy } from '@/lib/formFieldContext'
import { useFormFieldControl } from '@/composables/useFormFieldControl'

defineOptions({ inheritAttrs: false })

interface Option {
  value: string
  label: string
  /** Optional dimmed second line shown under the label in the dropdown. */
  description?: string
  /** Optional explanation shown on hover, for a menu that names each option alone. */
  tooltip?: string
  /** A non-selectable section header (e.g. "Claude" / "Codex"). Skipped by
   * keyboard navigation and ignored by selection. */
  header?: boolean
  /** Draw a divider above this row (e.g. an action row closing the list). */
  separator?: boolean
  /** The default in force: a ★ before the label marks it (the ✓ still marks the value). */
  isDefault?: boolean
  /** Shown dimmed so the whole scale stays visible, but no click, Enter / Space,
   * arrow key or first highlight picks it. */
  disabled?: boolean
}

const props = withDefaults(defineProps<{
  modelValue: string
  options: Option[]
  placeholder?: string
  // Mirrors Input's sizing (see controlStyles). Default 'sm' so a bare
  // <AppSelect> matches a bare <Input> on every screen. 'xs' sits in a row of
  // xs buttons: its menu keeps the 'sm' rows and is at least 12rem wide.
  size?: 'xs' | 'sm' | 'md' | 'chip'
  // 'outline' matches Button's outline variant, for a select sitting in a row
  // of chips (the detail windows' project chip): bordered, raised, clearly a control.
  variant?: 'default' | 'ghost' | 'outline'
  disabled?: boolean
  // A compact chip (the composer's) names its value shortly on the closed
  // trigger, while the menu keeps the full option labels.
  triggerLabel?: string
  // Accessible name of the trigger when its text alone is too terse.
  ariaLabel?: string
  // A value the form still needs (or cannot take): error border + aria-invalid.
  invalid?: boolean
}>(), {
  size: 'sm',
  variant: 'default',
  disabled: false,
  invalid: false,
})

const emit = defineEmits<{
  'update:modelValue': [value: string]
}>()

const { t } = useI18n()

const isOpen = ref(false)
// Esc closes only the list, not a Modal around it (capture phase, IME-safe).
useEscapeClose(isOpen)
const highlightedIndex = ref(-1)
// Focus stays on the trigger, so it names the list and its highlighted row for screen readers.
const listId = useId()
// Inside a SettingsRow or a FormField without its own ariaLabel the trigger reads "Label, Current value".
const valueId = useId()
const rowLabel = inject(SETTINGS_ROW_LABEL, null)
const attrs = useAttrs()
const { field, fieldAttrs } = useFormFieldControl(attrs)
const labelledBy = computed(() => {
  const own = { ariaLabel: props.ariaLabel, ariaLabelledby: attrs['aria-labelledby'] }
  const row = rowLabelledBy(rowLabel, own) ?? fieldLabelledBy(field?.state, own)
  return row && `${row} ${valueId}`
})
// id and aria-* name the control, so they go on the trigger (with the FormField's attrs, bound last:
// a field error adds aria-invalid="true" over the `invalid` prop's undefined);
// class, style, title, data-* and listeners stay on the wrapper, where they fell before.
// Functions, not computeds: a computed over attrs that starts empty would never see a later attr.
const isControlAttr = (key: string) => key === 'id' || key.startsWith('aria-')
function rootAttrs() {
  return Object.fromEntries(Object.entries(attrs).filter(([key]) => !isControlAttr(key)))
}
function controlAttrs() {
  const own = Object.fromEntries(Object.entries(attrs).filter(([key]) => isControlAttr(key)))
  return { ...own, ...fieldAttrs.value }
}
const listName = computed(() => props.ariaLabel ?? props.placeholder ?? t('common.select'))
const activeDescendant = computed(() => {
  const i = highlightedIndex.value
  return isOpen.value && i >= 0 && i < props.options.length && isSelectable(i) ? listboxOptionId(listId, i) : undefined
})
const triggerRef = ref<HTMLButtonElement | null>(null)
const listRef = ref<HTMLUListElement | null>(null)
const containerRef = ref<HTMLDivElement | null>(null)

// The dropdown is teleported to <body> so no ancestor's `overflow-hidden`
// (e.g. the surrounding Card) can clip it. Position it with fixed coords
// derived from the trigger's bounding rect, kept in sync while open.
const dropdownStyle = ref<Record<string, string>>({})

// Keep in sync with the list's max-height below.
const MAX_DROPDOWN_HEIGHT = 240
// The menu grows to its longest label (never narrower than the trigger), up to this.
const MAX_DROPDOWN_WIDTH = 320
const VIEWPORT_MARGIN = 8

function updatePosition() {
  const el = triggerRef.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  const spaceBelow = window.innerHeight - rect.bottom
  const spaceAbove = rect.top
  // Flip the menu above the trigger when there isn't room below but there is
  // above — so a composer pinned to the bottom of the screen isn't clipped.
  const openUp = spaceBelow < MAX_DROPDOWN_HEIGHT && spaceAbove > spaceBelow
  // The compact sizes are narrower than their option labels.
  const minMenuWidth = props.size === 'xs' || props.size === 'chip' ? `max(${rect.width}px, 12rem)` : `${rect.width}px`
  const available = Math.max(120, (openUp ? spaceAbove : spaceBelow) - 8)
  // A menu wider than its trigger can pass the window's right edge: shift it left.
  // Measured once rendered (`open` calls this again after the list mounts).
  const menuWidth = listRef.value?.offsetWidth ?? 0
  const left = Math.max(VIEWPORT_MARGIN, Math.min(rect.left, window.innerWidth - menuWidth - VIEWPORT_MARGIN))
  dropdownStyle.value = {
    position: 'fixed',
    ...(openUp ? { bottom: `${window.innerHeight - rect.top + 4}px` } : { top: `${rect.bottom + 4}px` }),
    left: `${left}px`,
    width: 'max-content',
    minWidth: minMenuWidth,
    maxWidth: `${MAX_DROPDOWN_WIDTH}px`,
    maxHeight: `${Math.min(MAX_DROPDOWN_HEIGHT, available)}px`,
  }
}

const selectedOption = computed(() =>
  props.options.find(o => o.value === props.modelValue) ?? null
)

const displayLabel = computed(() =>
  selectedOption.value?.label ?? (props.placeholder ?? t('common.select'))
)

// A field label alone hides the choice from a screen reader; "Account: Work" names both.
const triggerName = computed(() =>
  props.ariaLabel
    ? (selectedOption.value ? `${props.ariaLabel}: ${displayLabel.value}` : props.ariaLabel)
    : displayLabel.value,
)

function isSelectable(i: number): boolean {
  const o = props.options[i]
  return !o?.header && !o?.disabled
}

function open() {
  if (props.disabled) return
  isOpen.value = true
  highlightedIndex.value = props.options.findIndex((o, i) => isSelectable(i) && o.value === props.modelValue)
  if (highlightedIndex.value < 0) highlightedIndex.value = props.options.findIndex((_, i) => isSelectable(i))
  updatePosition()
  nextTick(() => {
    updatePosition()
    scrollHighlightedIntoView()
  })
}

function close() {
  isOpen.value = false
  highlightedIndex.value = -1
}

function toggle() {
  if (isOpen.value) close()
  else open()
}

function select(value: string) {
  // The rows' mousedown calls this for every row: a disabled one picks nothing.
  if (props.options.find((o) => o.value === value)?.disabled) return
  emit('update:modelValue', value)
  close()
  triggerRef.value?.focus()
}

/** Step the highlight to the next selectable row, skipping header rows. */
function moveHighlight(dir: 1 | -1) {
  const n = props.options.length
  let i = highlightedIndex.value
  for (let step = 0; step < n; step++) {
    i += dir
    if (i < 0 || i >= n) return
    if (isSelectable(i)) {
      highlightedIndex.value = i
      scrollHighlightedIntoView()
      return
    }
  }
}

function scrollHighlightedIntoView() {
  if (!listRef.value || highlightedIndex.value < 0) return
  // By id, not child position: a separator row renders an extra <li> before its option.
  const el = listRef.value.querySelector<HTMLElement>(`#${CSS.escape(listboxOptionId(listId, highlightedIndex.value))}`)
  el?.scrollIntoView({ block: 'nearest' })
}

function onKeydown(e: KeyboardEvent) {
  if (!isOpen.value) {
    if (e.key === 'Enter' || e.key === ' ' || e.key === 'ArrowDown') {
      e.preventDefault()
      open()
    }
    return
  }
  switch (e.key) {
    case 'ArrowDown':
      e.preventDefault()
      moveHighlight(1)
      break
    case 'ArrowUp':
      e.preventDefault()
      moveHighlight(-1)
      break
    case 'Enter':
    case ' ':
      e.preventDefault()
      if (highlightedIndex.value >= 0 && isSelectable(highlightedIndex.value)) {
        select(props.options[highlightedIndex.value].value)
      }
      break
    case 'Tab':
      close()
      break
  }
}

function onClickOutside(e: MouseEvent) {
  const target = e.target as Node
  const insideTrigger = containerRef.value?.contains(target)
  const insideList = listRef.value?.contains(target)
  if (!insideTrigger && !insideList) {
    close()
  }
}

function onReposition() {
  if (isOpen.value) updatePosition()
}

// A list scrolling under a still pointer gets a mousemove too (the engines' fake move, at the
// last pointer position): only a real move takes the highlight from the keyboard row. Every
// move is recorded, also where the pointer rests off the rows; the window listener is bubble
// phase, so a row (target phase) compares before the window records the move.
const pointer = pointerTracker()
const pointerAt = (e: MouseEvent): PointerPoint => ({ x: e.clientX, y: e.clientY })
function recordPointer(e: MouseEvent) {
  pointer.record(pointerAt(e))
}
function hoverRow(e: MouseEvent, i: number) {
  if (!isSelectable(i)) return
  if (pointer.moved(pointerAt(e))) highlightedIndex.value = i
}

onMounted(() => {
  document.addEventListener('mousedown', onClickOutside)
  // `true` (capture) so we catch scrolls on any ancestor scroll container.
  window.addEventListener('scroll', onReposition, true)
  window.addEventListener('resize', onReposition)
  window.addEventListener('mousemove', recordPointer, { passive: true })
})
onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onClickOutside)
  window.removeEventListener('scroll', onReposition, true)
  window.removeEventListener('resize', onReposition)
  window.removeEventListener('mousemove', recordPointer)
})

watch(isOpen, (val) => {
  if (!val) highlightedIndex.value = -1
})
</script>

<template>
  <div ref="containerRef" class="relative min-w-0" v-bind="rootAttrs()">
    <!-- Trigger -->
    <button
      ref="triggerRef"
      type="button"
      role="combobox"
      :disabled="disabled"
      :aria-haspopup="'listbox'"
      :aria-expanded="isOpen"
      :aria-controls="listId"
      :aria-activedescendant="activeDescendant"
      :aria-label="triggerName"
      :aria-labelledby="labelledBy"
      :aria-invalid="invalid || undefined"
      v-bind="controlAttrs()"
      :title="displayLabel"
      class="flex w-full items-center border transition-colors cursor-pointer select-none focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:opacity-50 disabled:cursor-not-allowed aria-[invalid=true]:border-destructive aria-[invalid=true]:focus-visible:ring-destructive"
      :class="[
        selectSize[size],
        size === 'chip' ? 'gap-0.5' : 'gap-2 rounded-md',
        // Same fixed height as Button / Input of this size.
        controlHeight[size],
        variant === 'ghost'
          ? 'border-transparent bg-transparent hover:bg-accent hover:text-accent-foreground'
          : variant === 'outline'
            ? [invalid ? 'border-destructive' : 'border-input', 'bg-card hover:bg-accent hover:text-accent-foreground']
            : [invalid ? 'border-destructive' : 'border-input', 'bg-card hover:bg-accent hover:text-accent-foreground'],
        isOpen && variant !== 'ghost' && 'border-ring ring-1 ring-ring',
        isOpen && variant === 'ghost' && 'bg-accent text-accent-foreground',
      ]"
      @click="toggle"
      @keydown="onKeydown"
    >
      <span class="flex flex-1 items-center gap-1.5 min-w-0">
        <slot name="leading" />
        <span
          :id="valueId"
          class="truncate min-w-0"
          :class="selectedOption ? 'text-foreground' : 'text-muted-foreground'"
        >{{ triggerLabel ?? displayLabel }}</span>
      </span>
      <ChevronDown
        class="shrink-0 text-muted-foreground transition-transform duration-200"
        :class="[
          isOpen && 'rotate-180',
          size === 'md' || size === 'chip' ? 'h-3.5 w-3.5' : 'h-3 w-3',
        ]"
      />
    </button>

    <!-- Dropdown — teleported to body so it isn't clipped by ancestor overflow. -->
    <Teleport to="body">
    <Transition
      enter-active-class="transition duration-150 ease-out"
      enter-from-class="opacity-0 translate-y-[-4px]"
      enter-to-class="opacity-100 translate-y-0"
      leave-active-class="transition duration-100 ease-in"
      leave-from-class="opacity-100 translate-y-0"
      leave-to-class="opacity-0 translate-y-[-4px]"
    >
      <ul
        v-if="isOpen"
        ref="listRef"
        data-app-select-dropdown
        :id="listId"
        role="listbox"
        :aria-label="listName"
        :aria-labelledby="rowLabelledBy(rowLabel, { ariaLabel }) ?? fieldLabelledBy(field?.state, { ariaLabel })"
        class="z-[100] min-w-32 overflow-auto rounded-md border border-popover-border bg-popover py-1 shadow-lg shadow-black/20 focus:outline-none"
        :style="dropdownStyle"
        tabindex="-1"
        @keydown="onKeydown"
      >
        <template v-for="(option, i) in options" :key="option.value">
          <!-- Non-selectable section header -->
          <li
            v-if="option.header"
            role="presentation"
            class="px-2 pt-2 pb-1"
          ><DropdownLabel>{{ option.label }}</DropdownLabel></li>
          <li v-else-if="option.separator" role="presentation" class="my-1 border-t border-border" />
          <li
            v-if="!option.header"
            :id="listboxOptionId(listId, i)"
            role="option"
            tabindex="-1"
            :aria-selected="option.value === modelValue"
            :aria-disabled="option.disabled || undefined"
            :title="option.tooltip"
            class="relative flex items-start gap-2 select-none transition-colors"
            :class="[
              size === 'md' ? selectOption.md : selectOption.sm,
              option.disabled ? 'cursor-not-allowed opacity-50' : 'cursor-pointer',
              highlightedIndex === i
                ? 'bg-accent text-accent-foreground'
                : 'text-foreground',
            ]"
            @mousemove="hoverRow($event, i)"
            @mousedown.prevent.left.exact="select(option.value)"
          >
            <Check
              class="shrink-0 text-primary mt-0.5 icon-tick"
              :class="[
                option.value === modelValue ? 'opacity-100' : 'opacity-0',
                size === 'md' ? 'h-3.5 w-3.5' : 'h-3 w-3',
              ]"
            />
            <span class="flex min-w-0 flex-col">
              <span class="flex min-w-0 items-center gap-1">
                <span
                  v-if="option.isDefault"
                  class="inline-flex shrink-0 text-primary"
                  role="img"
                  :title="t('common.default')"
                  :aria-label="t('common.default')"
                >
                  <Star :class="size === 'md' ? 'h-3.5 w-3.5' : 'h-3 w-3'" fill="currentColor" />
                </span>
                <span class="min-w-0 break-words">{{ option.label }}</span>
              </span>
              <span v-if="option.description" class="truncate text-2xs leading-tight text-muted-foreground">
                {{ option.description }}
              </span>
            </span>
          </li>
        </template>
      </ul>
    </Transition>
    </Teleport>
  </div>
</template>
