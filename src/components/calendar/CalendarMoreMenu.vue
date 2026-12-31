<script setup lang="ts">
// The ⋯ of a narrow Calendar window's header, holding what the wide header shows as
// buttons: pin on top and move back to the main window (the Calendar window only), and the
// "Calendar reminders" popover. The view owns each action; this only lists them.
import { useI18n } from 'vue-i18n'
import { Bell, MoreHorizontal, Pin, PinOff, SquareArrowDownLeft } from 'lucide-vue-next'
import { Button, DropdownItem, DropdownMenu } from '@/components/ui'

defineProps<{
  /** Pinned on top; null in the main window, which has no pin. */
  pinned: boolean | null
  /** The Calendar window can move back into the main window. */
  canMerge: boolean
}>()
const emit = defineEmits<{ pin: []; merge: []; reminders: [] }>()

const { t } = useI18n()
</script>

<template>
  <DropdownMenu align="right">
    <template #trigger="{ open }">
      <Button
        variant="outline"
        size="icon"
        aria-haspopup="menu"
        :aria-expanded="open"
        :aria-label="t('calendarPanel.menu.more')"
        :title="t('calendarPanel.menu.more')"
      >
        <MoreHorizontal class="h-4 w-4" aria-hidden="true" />
      </Button>
    </template>
    <DropdownItem v-if="pinned !== null" @click="emit('pin')">
      <component :is="pinned ? PinOff : Pin" class="h-3.5 w-3.5" aria-hidden="true" />
      {{ pinned ? t('calendarPanel.menu.unpin') : t('calendarPanel.menu.pin') }}
    </DropdownItem>
    <DropdownItem v-if="canMerge" @click="emit('merge')">
      <SquareArrowDownLeft class="h-3.5 w-3.5" aria-hidden="true" /> {{ t('nav.mergeBack') }}
    </DropdownItem>
    <DropdownItem @click="emit('reminders')">
      <Bell class="h-3.5 w-3.5" aria-hidden="true" /> {{ t('calendarReminders.bell') }}
    </DropdownItem>
  </DropdownMenu>
</template>
