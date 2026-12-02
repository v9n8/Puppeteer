<script setup lang="ts">
// Checkbox: a 16px box with the bold tick. By default it is the control itself,
// a <button role="checkbox">: Space / Enter toggle it, it has a focus ring and
// `disabled`, and it emits `update:modelValue`. Put it in a <label> and the
// label text toggles it too.
//
// - `indicator`: draw the box only (hidden from screen readers, not focusable),
//   for a row that is itself the control, e.g. a permission prompt's option.
// - `round`: a round box, for single-choice rows.
// - `indeterminate`: the mixed state of a select-all (a dash, aria-checked="mixed");
//   a click still emits `!modelValue`, so the caller decides what it means.
// - `label`: accessible name (and tooltip) when no <label> text names it.
// - The click area is 4px wider on every side (an invisible `before:` layer, so
//   the box in the layout keeps its size), as in ToggleSwitch.
// - A click an ancestor already cancelled (preventDefault, e.g. the end of a drag)
//   does not toggle, as with a native checkbox.
import { computed } from 'vue'
import { Check, Minus } from 'lucide-vue-next'

const props = withDefaults(defineProps<{
  modelValue: boolean
  disabled?: boolean
  label?: string
  indicator?: boolean
  round?: boolean
  indeterminate?: boolean
}>(), {
  disabled: false,
  label: undefined,
  indicator: false,
  round: false,
  indeterminate: false,
})

const emit = defineEmits<{ 'update:modelValue': [value: boolean] }>()

const boxClass = computed(() => [
  'flex h-4 w-4 shrink-0 items-center justify-center border transition-colors',
  props.round ? 'rounded-full' : 'rounded-[4px]',
  props.modelValue || props.indeterminate ? 'border-primary bg-primary text-primary-foreground' : 'border-input bg-card',
])

function onClick(e: MouseEvent) {
  if (e.defaultPrevented) return
  emit('update:modelValue', !props.modelValue)
}
</script>

<template>
  <span v-if="indicator" :class="boxClass" aria-hidden="true">
    <Check v-if="modelValue" class="h-3 w-3 icon-tick" />
  </span>
  <button
    v-else
    type="button"
    role="checkbox"
    :aria-checked="indeterminate ? 'mixed' : modelValue"
    :aria-label="label"
    :title="label"
    :disabled="disabled"
    class="relative cursor-pointer before:absolute before:-inset-1 before:content-[''] focus:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
    :class="[boxClass, !modelValue && !indeterminate && !disabled && 'hover:border-primary']"
    @click="onClick"
  >
    <Minus v-if="indeterminate" class="h-3 w-3" />
    <Check v-else-if="modelValue" class="h-3 w-3 icon-tick" />
  </button>
</template>
