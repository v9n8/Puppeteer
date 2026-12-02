<script setup lang="ts">
// A sub-agent's state as an icon (UX-111): each state has its own shape, not
// only its own colour — spinner, hourglass (no news, UX-113), check, cross, stop.
import { CheckCircle2, CircleStop, Hourglass, XCircle } from 'lucide-vue-next'
import { Spinner } from '@/components/ui'
import type { SubagentState } from '@/lib/subagentList'

defineProps<{ state: SubagentState }>()
</script>

<template>
  <Spinner v-if="state === 'running'" size="xs" class="shrink-0 text-primary" />
  <Hourglass v-else-if="state === 'stale'" class="h-3 w-3 shrink-0 text-warning" />
  <XCircle v-else-if="state === 'error'" class="h-3 w-3 shrink-0 text-destructive" />
  <CircleStop v-else-if="state === 'stopped'" class="h-3 w-3 shrink-0 text-foreground/45" />
  <CheckCircle2 v-else class="h-3 w-3 shrink-0 text-success/80" />
</template>
