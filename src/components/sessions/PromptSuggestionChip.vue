<script lang="ts">
import { reactive } from 'vue'

// Hidden suggestions, by run and text: kept while the window lives, so going to
// another session and back does not bring a hidden one back.
const hidden = reactive(new Set<string>())
</script>

<script setup lang="ts">
// The SDK's suggested next prompt under the last turn (UX-104, lib/promptSuggestion).
// A click puts it in the composer to edit first; it is never sent from here.
// Not part of the ⌘F text (`search-skip`).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Sparkles, X } from 'lucide-vue-next'

const props = defineProps<{ runId: string; text: string }>()
const emit = defineEmits<{ (e: 'use', text: string): void }>()
const { t } = useI18n()

const key = computed(() => `${props.runId}\n${props.text}`)
</script>

<template>
  <div
    v-if="!hidden.has(key)"
    class="search-skip mt-3 flex min-w-0 items-center gap-1"
    role="group"
    :aria-label="t('run.suggestionLabel')"
  >
    <button
      type="button"
      class="flex min-w-0 items-center gap-1.5 rounded-full border border-border bg-muted/60 px-3 py-1 text-xs text-foreground/80 hover:bg-accent/60 hover:text-foreground transition-colors cursor-pointer"
      :title="t('run.suggestionUse')"
      @click="emit('use', text)"
    >
      <Sparkles class="h-3.5 w-3.5 shrink-0 text-primary" aria-hidden="true" />
      <span class="min-w-0 truncate">{{ text }}</span>
    </button>
    <button
      type="button"
      class="flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-muted-foreground hover:bg-accent/60 hover:text-foreground transition-colors cursor-pointer"
      :title="t('run.suggestionDismiss')"
      :aria-label="t('run.suggestionDismiss')"
      @click="hidden.add(key)"
    >
      <X class="h-3.5 w-3.5" aria-hidden="true" />
    </button>
  </div>
</template>
