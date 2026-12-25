<script setup lang="ts">
// Section title on the PR inbox "All" tab ("To review", "My PRs"): name, count
// and a chevron; a click opens that list's own tab (search, filters). The slot
// holds controls beside the title (outside the heading, so not in its name).
import { useI18n } from 'vue-i18n'
import { ChevronRight } from 'lucide-vue-next'

defineProps<{
  title: string
  count: number
}>()

const emit = defineEmits<{ open: [] }>()

const { t } = useI18n()
</script>

<template>
  <div class="mb-2 flex min-h-8 items-center justify-between gap-2">
    <h2 class="flex min-h-8 min-w-0 items-center">
      <button
        type="button"
        class="group/section -ml-1.5 flex min-h-8 min-w-0 items-center gap-2 rounded-sm px-1.5 text-left text-md font-semibold cursor-pointer hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :aria-label="t('prInbox.all.openSection', { section: title, count })"
        @click="emit('open')"
      >
        <span class="truncate group-hover/section:text-primary transition-colors">{{ title }}</span>
        <span class="flex h-4 min-w-4 shrink-0 items-center justify-center rounded-full bg-muted px-1.5 text-2xs font-medium text-muted-foreground">
          {{ count }}
        </span>
        <ChevronRight class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      </button>
    </h2>
    <slot />
  </div>
</template>
