<script setup lang="ts">
// Shared multi-line text field. Mirrors Input's look/sizing (from
// controlStyles) plus vertical resize, so textareas stay in sync with inputs
// across every screen.
import { computed, useAttrs } from 'vue'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'
import { useFormFieldControl } from '@/composables/useFormFieldControl'
import { controlSize, fieldBase } from './controlStyles'

defineOptions({ inheritAttrs: false })

const textarea = cva(`${fieldBase} resize-y`, {
  // `sm`: padding 8px 10px and 19.5px line-height (mockup); cn() lets py-2 win over py-1.5.
  variants: { size: { ...controlSize, sm: `${controlSize.sm} py-2 leading-[calc(1.21875rem*var(--text-scale))]` } },
  defaultVariants: { size: 'sm' },
})

type TextareaVariants = VariantProps<typeof textarea>

const props = withDefaults(defineProps<{
  modelValue?: string | null
  size?: TextareaVariants['size']
  disabled?: boolean
  /** Code-like values (JSON, commands, keys). */
  mono?: boolean
}>(), {
  disabled: false,
  mono: false,
})

const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

const attrs = useAttrs()
const classes = computed(() =>
  cn(textarea({ size: props.size }), props.mono && 'font-mono', attrs.class as string | undefined),
)
// Inside a FormField: the label's id, the hint / error description, invalid and required.
const { fieldAttrs } = useFormFieldControl(attrs)
</script>

<template>
  <textarea
    v-bind="{ ...attrs, class: undefined, ...fieldAttrs }"
    :value="modelValue ?? ''"
    :disabled="disabled"
    :class="classes"
    @input="emit('update:modelValue', ($event.target as HTMLTextAreaElement).value)"
  />
</template>
