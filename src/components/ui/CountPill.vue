<script setup lang="ts">
// The one count pill: page header, tab strips and sidebar rows share this
// shape. `default` is the neutral secondary chip; `warning` / `danger` / `info` /
// `success` / `primary` are solid tone fills (the border takes the fill colour so
// the size stays equal). `size="sm"` (16px) is the chip on a sidebar rail icon, the
// runs dock, the phone tab bar and group headings; it has a min height, not a fixed
// one, so a larger text size grows the box instead of clipping the digits.
// `label` names the count ("2 runs waiting for permission") for the tooltip and
// screen readers, which would otherwise read a bare number.
withDefaults(
  defineProps<{
    tone?: 'default' | 'warning' | 'danger' | 'info' | 'success' | 'primary'
    size?: 'sm' | 'md'
    label?: string
  }>(),
  {
    tone: 'default',
    size: 'md',
    label: undefined,
  },
)
</script>

<template>
  <span
    class="flex shrink-0 items-center justify-center rounded-full border text-2xs font-semibold leading-none"
    :class="{
      'h-5 min-w-5 px-[5px]': size === 'md',
      'min-w-4 min-h-4 px-[3px]': size === 'sm',
      'border-border bg-secondary text-foreground': tone === 'default',
      'border-warning bg-warning text-warning-foreground': tone === 'warning',
      'border-destructive bg-destructive text-destructive-foreground': tone === 'danger',
      'border-info bg-info text-info-foreground': tone === 'info',
      'border-success bg-success text-success-foreground': tone === 'success',
      'border-primary bg-primary text-primary-foreground': tone === 'primary',
    }"
    :title="label"
  >
    <span :aria-hidden="label ? 'true' : undefined"><slot /></span>
    <span v-if="label" class="sr-only">{{ label }}</span>
  </span>
</template>
