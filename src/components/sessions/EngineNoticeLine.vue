<script setup lang="ts">
// A line the engine shows the user (system / informational): a hook's block
// reason or feedback. Plain text (it can be a hook's stderr), never HTML.
import { useI18n } from 'vue-i18n'
import { AlertTriangle, Info } from 'lucide-vue-next'

defineProps<{ level: string; text: string }>()
const { t } = useI18n()
</script>

<template>
  <div
    role="note"
    class="my-1 flex min-w-0 items-start gap-2 text-xs"
    :class="level === 'warning' ? 'text-warning' : 'text-muted-foreground'"
  >
    <component :is="level === 'warning' ? AlertTriangle : Info" class="mt-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
    <span class="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]">{{ t('streamLog.engineNotice', { text }) }}</span>
  </div>
</template>
