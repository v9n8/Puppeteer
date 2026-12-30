<script setup lang="ts">
// Loading spinner: the turning Loader2 in the icon sizes of DESIGN_SYSTEM.md
// (xs 12px, sm 14px, md 16px, lg 24px). Its stroke comes from the `.lucide`
// size rules in main.css. `tone` colours it (none: the text colour around it);
// other classes (margin) pass through to the icon.
import { Loader2 } from 'lucide-vue-next'

const SIZE = { xs: 'h-3 w-3', sm: 'h-3.5 w-3.5', md: 'h-4 w-4', lg: 'h-6 w-6' } as const
const TONE = { muted: 'text-muted-foreground', primary: 'text-primary', info: 'text-info' } as const

withDefaults(defineProps<{ size?: keyof typeof SIZE; tone?: keyof typeof TONE }>(), { size: 'sm' })
</script>

<template>
  <Loader2 class="animate-spin" :class="[SIZE[size], tone && TONE[tone]]" />
</template>
