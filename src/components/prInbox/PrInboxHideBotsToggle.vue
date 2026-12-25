<script setup lang="ts">
// "Hide bots" in the PR inbox search row, next to Filters / Display: one click,
// not a switch buried in a popover. A toggle button keeps one name (aria-label)
// and reports its state through aria-pressed; the tooltip names what a click does.
import { useI18n } from 'vue-i18n'
import { usePrInboxStore } from '@/stores/prInbox'
import { Button } from '@/components/ui'
import { Bot } from 'lucide-vue-next'

const { t } = useI18n()
const store = usePrInboxStore()
</script>

<template>
  <Button
    variant="outline"
    class="shrink-0"
    :class="store.hideBots ? 'bg-accent text-foreground' : ''"
    :aria-pressed="store.hideBots"
    :aria-label="t('prInbox.hideBots')"
    :title="store.hideBots ? t('prInbox.showBotsAction') : t('prInbox.hideBots')"
    @click="store.setHideBots(!store.hideBots)"
  >
    <Bot class="h-3.5 w-3.5" />
  </Button>
</template>
