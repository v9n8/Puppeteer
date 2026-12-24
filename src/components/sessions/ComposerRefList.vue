<script setup lang="ts">
// The references the draft makes (a cached PR's `owner/repo#N`), one row each
// under the composer's textarea: the token, what it names, and a warning icon
// when the agent may not be able to read it. A row with `open` (a side chat)
// is the place to click: its title opens what it names.
import { AlertTriangle } from 'lucide-vue-next'
import { InfoTip } from '@/components/ui'
import type { ComposerRefRow } from './useComposerPrMention'

defineProps<{ rows: ComposerRefRow[] }>()
</script>

<template>
  <ul v-if="rows.length" data-composer-refs class="space-y-0.5 px-3 pb-1.5 text-2xs text-muted-foreground">
    <li v-for="row in rows" :key="row.key" class="flex min-w-0 items-center gap-1.5">
      <span class="shrink-0 font-mono text-foreground/80">{{ row.label }}</span>
      <button
        v-if="row.open"
        type="button"
        class="truncate cursor-pointer text-left hover:underline"
        :title="row.title"
        :aria-label="`${row.open.label}: ${row.title}`"
        @click="row.open.run()"
      >
        {{ row.title }}
      </button>
      <span v-else class="truncate" :title="row.title">{{ row.title }}</span>
      <span v-if="row.warning" class="inline-flex shrink-0">
        <InfoTip :text="row.warning">
          <template #trigger>
            <AlertTriangle class="h-3 w-3 text-warning" :aria-label="row.warning" />
          </template>
        </InfoTip>
      </span>
      <button v-if="row.action" type="button" class="shrink-0 cursor-pointer text-primary hover:underline" @click="row.action?.run()">
        {{ row.action.label }}
      </button>
    </li>
  </ul>
</template>
