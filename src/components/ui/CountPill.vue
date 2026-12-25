<script setup lang="ts">
// The one count pill: page header, tab strips and sidebar rows share this
// shape. `default` is the neutral secondary chip; `warning` / `danger` / `info`
// are solid tone fills (the border takes the fill colour so the size stays equal).
// `label` names the count ("2 runs waiting for permission") for the tooltip and
// screen readers, which would otherwise read a bare number.
withDefaults(defineProps<{ tone?: 'default' | 'warning' | 'danger' | 'info'; label?: string }>(), {
  tone: 'default',
  label: undefined,
})
</script>

<template>
  <span
    class="flex h-5 min-w-5 shrink-0 items-center justify-center rounded-full border px-[5px] text-2xs font-semibold leading-none"
    :class="{
      'border-border bg-secondary text-foreground': tone === 'default',
      'border-warning bg-warning text-warning-foreground': tone === 'warning',
      'border-destructive bg-destructive text-destructive-foreground': tone === 'danger',
      'border-info bg-info text-info-foreground': tone === 'info',
    }"
    :title="label"
  >
    <span :aria-hidden="label ? 'true' : undefined"><slot /></span>
    <span v-if="label" class="sr-only">{{ label }}</span>
  </span>
</template>
