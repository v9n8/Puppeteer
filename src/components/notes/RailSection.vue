<script setup lang="ts">
// A collapsible section of the Notes rail (components/notes/NotesRail). Level 1
// (Filters, Sort & group): upper-case bold with an icon and a badge. Level 2 (Status,
// Priority…): bold with a pill. The level-2 body — the options, level 3 — sits indented
// on a vertical guide line.
import type { Component } from 'vue'
import { ChevronDown, ChevronRight } from 'lucide-vue-next'

defineProps<{
  level: 1 | 2
  label: string
  icon?: Component
  /** Level 1: the number of filter groups in force (hidden at 0). */
  badge?: number
  /** Level 2: the number of options picked (hidden at 0). */
  pill?: number
}>()

const open = defineModel<boolean>('open', { required: true })
</script>

<template>
  <div>
    <button
      type="button"
      class="flex w-full cursor-pointer items-center gap-1.5 rounded-sm p-1 text-left text-foreground hover:bg-accent"
      :class="level === 1 ? 'text-2xs font-bold uppercase tracking-wider' : 'pl-2.5 text-xs font-semibold'"
      :aria-expanded="open"
      @click="open = !open"
    >
      <component :is="open ? ChevronDown : ChevronRight" class="h-3 w-3 shrink-0 text-muted-foreground" />
      <component :is="icon" v-if="icon" class="h-3.5 w-3.5 shrink-0" />
      <span class="min-w-0 flex-1 truncate">{{ label }}</span>
      <span
        v-if="level === 1 && badge"
        class="flex h-4.5 min-w-4.5 shrink-0 items-center justify-center rounded-full bg-primary px-1.5 text-2xs font-medium normal-case tracking-normal tabular-nums text-primary-foreground"
      >
        {{ badge }}
      </span>
      <span
        v-else-if="level === 2 && pill"
        class="flex h-4 shrink-0 items-center rounded-full bg-primary/15 px-1.5 text-2xs font-semibold tabular-nums text-primary"
      >
        {{ pill }}
      </span>
    </button>
    <div v-if="open" :class="level === 1 ? 'mt-1 flex flex-col gap-0.5' : 'mb-1.5 ml-[17px] mt-px flex flex-col gap-px border-l border-border pl-2'">
      <slot />
    </div>
  </div>
</template>
