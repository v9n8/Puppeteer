<script setup lang="ts">
/** The search row under a tab header (Sessions, Notes), with its own clear button. */
import { Search, X } from 'lucide-vue-next'
import { enterUnlessIme } from '@/lib/imeKey'

defineProps<{
  placeholder: string
  clearLabel: string
}>()

const query = defineModel<string>({ required: true })

const emit = defineEmits<{
  /** Enter (the keyboard's Search key): search now instead of after the pause. */
  submit: []
}>()
</script>

<template>
  <div class="shrink-0 px-3 py-2 border-b border-border/40">
    <div class="relative">
      <Search
        class="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
        aria-hidden="true"
      />
      <input
        v-model="query"
        type="search"
        inputmode="search"
        autocomplete="off"
        :placeholder="placeholder"
        :aria-label="placeholder"
        class="search-input w-full rounded-md border border-border bg-background py-1.5 pl-7 pr-9 text-sm outline-none placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring"
        @keydown.enter="enterUnlessIme($event, () => emit('submit'))"
      />
      <button
        v-if="query.trim()"
        type="button"
        class="absolute right-1.5 top-1/2 inline-flex h-5 w-5 -translate-y-1/2 items-center justify-center rounded text-muted-foreground hover:text-foreground cursor-pointer before:absolute before:-inset-2 before:content-['']"
        :title="clearLabel"
        :aria-label="clearLabel"
        @click="query = ''"
      >
        <X class="h-3.5 w-3.5" />
      </button>
    </div>
  </div>
</template>

<style scoped>
/* `type="search"` gets a native clear button in WebKit/Blink, which would sit
   next to ours — two X's side by side. */
.search-input::-webkit-search-cancel-button,
.search-input::-webkit-search-decoration {
  -webkit-appearance: none;
  appearance: none;
}
</style>
