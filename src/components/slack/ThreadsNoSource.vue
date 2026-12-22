<script setup lang="ts">
// The Threads screen while no registered chat source is on (e.g. only Telegram,
// before its type exists): say why instead of calling Slack commands that refuse.
import { useI18n } from 'vue-i18n'
import { MessagesSquare } from 'lucide-vue-next'

const { t } = useI18n()
</script>

<template>
  <div class="flex flex-col items-center justify-center gap-2 px-6 text-center">
    <MessagesSquare class="h-6 w-6 text-muted-foreground" />
    <p class="max-w-sm text-xs text-muted-foreground">{{ t('channels.noSource') }}</p>
  </div>
</template>
