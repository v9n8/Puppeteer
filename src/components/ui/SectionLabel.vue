<script setup lang="ts">
// Heading of a group of fields in a form or card (DESIGN_SYSTEM.md → Group headings): small, semibold,
// muted, sentence case. No uppercase / letter-spacing, which shouts at 13px. `as` sets the heading level
// for the page outline; `actions` holds a small button on the right.
withDefaults(defineProps<{ as?: string }>(), { as: 'h3' })
</script>

<template>
  <div class="flex min-w-0 items-center justify-between gap-2">
    <component :is="as" class="text-2xs font-semibold text-muted-foreground"><slot /></component>
    <div v-if="$slots.actions" class="flex shrink-0 items-center gap-1"><slot name="actions" /></div>
  </div>
</template>
