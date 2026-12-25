<script setup lang="ts">
// Shared text input. Matches the app's bg-background + border + focus-ring style.
import { computed, inject, useAttrs } from 'vue'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'
import { SETTINGS_ROW_LABEL, rowLabelledBy } from '@/lib/settingsRowLabel'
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
}>(), {
  type: 'text',
  disabled: false,
})

const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

const attrs = useAttrs()
const classes = computed(() =>
  cn(input({ size: props.size }), controlHeight[props.size ?? 'sm'], attrs.class as string | undefined),
)
const rowLabel = inject(SETTINGS_ROW_LABEL, null)
const labelledBy = computed(() =>
  rowLabelledBy(rowLabel, { ariaLabel: attrs['aria-label'], ariaLabelledby: attrs['aria-labelledby'] }),
)
</script>

<template>
  <input
    :aria-labelledby="labelledBy"
    v-bind="{ ...attrs, class: undefined }"
    :type="type"
    :value="modelValue"
    :disabled="disabled"
    :class="classes"
    @input="emit('update:modelValue', ($event.target as HTMLInputElement).value)"
  />
</template>
