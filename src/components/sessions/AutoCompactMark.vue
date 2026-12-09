<script setup lang="ts">
// The one-line mark under the `/compact` the app sent by itself shortly
// before the prompt cache expired (TR-16, `runs/precompact.rs`). Not a
// message: no buttons, and not part of the ⌘F text (`search-skip`).
import { useI18n } from 'vue-i18n'
import { Shrink } from 'lucide-vue-next'

const { t } = useI18n()
</script>

<template>
  <div role="note" class="auto-compact-mark search-skip my-2 flex min-w-0 items-center gap-1.5 text-[13px] text-muted-foreground">
    <Shrink class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
    <span class="min-w-0 break-words">{{ t('precompact.mark') }}</span>
  </div>
</template>
