<script setup lang="ts">
// On/off switch. Controlled: shows `checked` and emits `toggle`; the parent
// decides what a click does (a saved server applies at once, a draft only
// flips a field).
//
// - `size`: `sm` (h-5, list rows / compact cards) or `md` (h-6, settings rows).
// - The click area is 4px wider on every side (an invisible `before:` layer, so the box
//   in the layout keeps its size): 28px+ high, as the touch-target rule asks.
// - `checked: 'mixed'` = some members on (group toggles) — knob in the middle.
// - `indicator`: draw the track only (hidden from screen readers, not focusable, no
//   click), for a row that is itself the <button role="switch">, e.g. a popover option.
import { computed, inject, useAttrs } from 'vue'
import { SETTINGS_ROW_LABEL, rowLabelledBy } from '@/lib/settingsRowLabel'
import Spinner from './Spinner.vue'

const props = withDefaults(defineProps<{
  checked: boolean | 'mixed'
  disabled?: boolean
  /** A spinner in the knob while the change is being applied. */
  loading?: boolean
  label?: string
  size?: 'sm' | 'md'
  indicator?: boolean
}>(), {
  disabled: false,
  loading: false,
  label: undefined,
  size: 'sm',
  indicator: false,
})

const emit = defineEmits<{ toggle: [] }>()

const KNOB = {
  sm: { box: 'h-3.5 w-3.5', on: 'translate-x-[18px]', mixed: 'translate-x-[10.5px]', off: 'translate-x-[3px]' },
  md: { box: 'h-4 w-4', on: 'translate-x-6', mixed: 'translate-x-3.5', off: 'translate-x-1' },
} as const

// Inside a SettingsRow the row label names the switch, unless `label` or a caller's aria-* already does.
const attrs = useAttrs()
const rowLabel = inject(SETTINGS_ROW_LABEL, null)
const labelledBy = computed(() =>
  rowLabelledBy(rowLabel, { ariaLabel: props.label ?? attrs['aria-label'], ariaLabelledby: attrs['aria-labelledby'] }),
)

const state = computed(() => (props.checked === 'mixed' ? 'mixed' : props.checked ? 'on' : 'off'))
const trackClass = computed(() => [
  props.size === 'md' ? 'h-6 w-11' : 'h-5 w-9',
  state.value === 'on' ? 'bg-primary' : state.value === 'mixed' ? 'bg-primary/40' : 'bg-muted-foreground/30',
])
const knobClass = computed(() => [KNOB[props.size].box, KNOB[props.size][state.value]])
</script>

<template>
  <span
    v-if="indicator"
    aria-hidden="true"
    class="ui-switch relative inline-flex shrink-0 items-center rounded-full transition-colors"
    :class="trackClass"
  >
    <span
      class="ui-switch-knob inline-flex transform items-center justify-center rounded-full bg-white shadow transition-transform"
      :class="knobClass"
    />
  </span>
  <button
    v-else
    type="button"
    role="switch"
    :aria-checked="checked === 'mixed' ? 'mixed' : checked"
    :aria-label="label"
    :aria-labelledby="labelledBy"
    :title="label"
    :disabled="disabled || loading"
    class="ui-switch relative inline-flex shrink-0 before:absolute before:-inset-1 before:content-[''] cursor-pointer items-center rounded-full transition-colors focus:outline-none focus-visible:ring-2 focus-visible:ring-primary/50 disabled:cursor-not-allowed disabled:opacity-50"
    :class="trackClass"
    @click="emit('toggle')"
  >
    <span
      class="ui-switch-knob inline-flex transform items-center justify-center rounded-full bg-white shadow transition-transform"
      :class="knobClass"
    >
      <Spinner v-if="loading" size="xs" class="text-primary" />
    </span>
  </button>
</template>
