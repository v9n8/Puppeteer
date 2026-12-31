<script setup lang="ts">
// Calendar display options: event reminders only. The calendar choice, lunar and
// auto-translate switches live in CalendarPicker ("Calendars ▾"). Every row drives
// the store directly.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { Settings2, Bell } from 'lucide-vue-next'
import { Button, AppSelect, ToggleSwitch } from '@/components/ui'
import { useGoogleCalendarStore } from '@/stores/googleCalendar'

const store = useGoogleCalendarStore()
const { t } = useI18n()

const settingsOpen = ref(false)
const settingsWrap = ref<HTMLElement | null>(null)
onClickOutside(settingsWrap, () => { settingsOpen.value = false })

const LEAD_OPTIONS = computed(() => [
  { value: '5', label: t('calendar.view.leadMin', { n: 5 }) },
  { value: '10', label: t('calendar.view.leadMin', { n: 10 }) },
  { value: '15', label: t('calendar.view.leadMin', { n: 15 }) },
  { value: '30', label: t('calendar.view.leadMin', { n: 30 }) },
  { value: '60', label: t('calendar.view.leadHour') },
])
</script>

<template>
  <div ref="settingsWrap" class="relative">
    <Button
      variant="outline"
      size="icon"
      :aria-label="t('calendar.view.displayOptions')"
      :title="t('calendar.view.displayOptions')"
      :class="settingsOpen ? 'bg-accent text-foreground' : ''"
      @click="settingsOpen = !settingsOpen"
    >
      <Settings2 class="h-3.5 w-3.5" />
    </Button>

    <div
      v-if="settingsOpen"
      class="absolute right-0 top-full z-50 mt-2 w-64 rounded-lg border border-popover-border bg-popover p-3 shadow-xl shadow-black/30"
    >
      <!-- Reminders -->
      <div>
        <button
          type="button"
          role="switch"
          :aria-checked="store.reminderEnabled"
          class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="store.setReminderEnabled(!store.reminderEnabled)"
        >
          <Bell class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1">
            <span class="block text-sm text-foreground">{{ t('calendar.view.eventReminders') }}</span>
          </span>
          <ToggleSwitch indicator :checked="store.reminderEnabled" />
        </button>
        <div v-if="store.reminderEnabled" class="mt-2 flex items-center gap-2 px-1">
          <span class="text-2xs text-muted-foreground">{{ t('calendar.view.remindBefore') }}</span>
          <AppSelect
            :model-value="String(store.reminderLeadMin)"
            :options="LEAD_OPTIONS"
            size="sm"
            class="w-28"
            :aria-label="t('calendar.view.remindBefore')"
            @update:model-value="v => store.setReminderLeadMin(Number(v))"
          />
        </div>
      </div>
    </div>
  </div>
</template>
