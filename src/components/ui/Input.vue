<script setup lang="ts">
// Shared text input. Matches the app's bg-background + border + focus-ring style.
import { computed, inject, useAttrs } from 'vue'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'
import { SETTINGS_ROW_LABEL, rowLabelledBy } from '@/lib/settingsRowLabel'
import { useFormFieldControl } from '@/composables/useFormFieldControl'
import { controlHeight, controlSize, fieldBase } from './controlStyles'

defineOptions({ inheritAttrs: false })

const input = cva(fieldBase, {
  variants: { size: { ...controlSize } },
  defaultVariants: { size: 'sm' },
})

type InputVariants = VariantProps<typeof input>

const props = withDefaults(defineProps<{
  modelValue?: string | number | null
  size?: InputVariants['size']
  type?: string
  disabled?: boolean
  /** Code-like values (keys, ARNs, commands, URLs). */
  mono?: boolean
  /** Leaves 32px at the start for an icon the host draws over the field. */
  leadingIcon?: boolean
  /** Leaves 32px at the end for a clear button the host draws over the field. */
  trailingAction?: boolean
}>(), {
  type: 'text',
  disabled: false,
  mono: false,
  leadingIcon: false,
  trailingAction: false,
})

const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

const attrs = useAttrs()
const classes = computed(() =>
  cn(
    input({ size: props.size }),
    controlHeight[props.size ?? 'sm'],
    props.mono && 'font-mono',
    props.leadingIcon && 'pl-8',
    props.trailingAction && 'pr-8',
    attrs.class as string | undefined,
  ),
)
const rowLabel = inject(SETTINGS_ROW_LABEL, null)
const labelledBy = computed(() =>
  rowLabelledBy(rowLabel, { ariaLabel: attrs['aria-label'], ariaLabelledby: attrs['aria-labelledby'] }),
)
// Inside a FormField: the label's id, the hint / error description, invalid and required.
const { fieldAttrs } = useFormFieldControl(attrs)
</script>

<template>
  <input
    :aria-labelledby="labelledBy"
    v-bind="{ ...attrs, class: undefined, ...fieldAttrs }"
    :type="type"
    :value="modelValue"
    :disabled="disabled"
    :class="classes"
    @input="emit('update:modelValue', ($event.target as HTMLInputElement).value)"
  />
</template>
