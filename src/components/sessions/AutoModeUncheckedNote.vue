<script setup lang="ts">
// The muted note under a turn that ended well although the CLI flagged it
// because auto mode could not check some actions (FU-58,
// lib/autoModeUnchecked). Not a failure, so no red card and no retry hint;
// the CLI text stays word for word because a skipped action may really not
// have run. Not part of the ⌘F text (`search-skip`).
import { useI18n } from 'vue-i18n'
import { ShieldQuestion } from 'lucide-vue-next'

defineProps<{ reasons: string[] }>()

const { t } = useI18n()
</script>

<template>
  <div role="note" class="search-skip my-2 flex min-w-0 items-start gap-1.5 text-xs text-muted-foreground">
    <ShieldQuestion class="mt-px h-3.5 w-3.5 shrink-0" aria-hidden="true" />
    <div class="min-w-0">
      <div>{{ t('streamLog.autoModeUnchecked') }}</div>
      <div v-for="(reason, i) in reasons" :key="i" class="whitespace-pre-wrap break-words">{{ reason }}</div>
    </div>
  </div>
</template>
