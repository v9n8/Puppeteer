<script setup lang="ts">
// Bell button + popover of the Calendar header: the app's own event reminders (the
// scheduler is components/CalendarReminder.vue in the main window). On / off with the
// lead time, all-day events at 09:00, and a warning when this machine refused the last
// reminder. Every value is an app setting, so the main window follows a change made in
// the Calendar window. Built like NotesOptionsPopover; the lead uses AppSelect, whose
// teleported menu is not an outside click.
import { computed, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { Bell, BellOff } from 'lucide-vue-next'
import { AppSelect, Banner, Button, Checkbox } from '@/components/ui'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useGoogleCalendarStore } from '@/stores/googleCalendar'
import { desktopOs } from '@/lib/terminalApps'
import {
  MACOS_NOTIFICATION_SETTINGS_URL, REMINDER_BLOCKED_SETTING, REMINDER_ENABLED_SETTING, REMINDER_LEADS,
  REMINDER_LEAD_SETTING, REMIND_ALL_DAY_SETTING, type ReminderSettingsRaw,
} from '@/lib/calendarReminders'

const { t } = useI18n()
const store = useGoogleCalendarStore()
const appSettings = useAppSettingsStore()
const { toastError } = useFeatureErrorToast()
const { openLink } = useOpenExternal()

// Ties each row's <label> to its box, so the label text toggles it too; the box
// carries the name (a <label> around a role="checkbox" button does not name it in
// WebKit), the text is hidden from screen readers so it is read once.
const uid = useId()
const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => { open.value = false }, { ignore: ['[data-app-select-dropdown]'] })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

watch(open, (isOpen) => {
  if (isOpen) appSettings.ensureLoaded().catch(e => console.warn('[calendar] app settings not loaded', e))
})

// Only macOS has a settings pane the opener may show (src-tauri/capabilities/default.json).
const isMac = desktopOs(navigator.userAgent) === 'macos'

const settings = computed(() => store.reminderSettings)
const blocked = computed(() => appSettings.settings?.[REMINDER_BLOCKED_SETTING] === '1')

function leadLabel(n: number): string {
  return n === 60 ? t('calendarReminders.leadHour') : t('calendarReminders.leadMin', { n })
}
const leadOptions = computed(() => REMINDER_LEADS.map(n => ({ value: String(n), label: leadLabel(n) })))
const tooltip = computed(() =>
  settings.value.enabled
    ? t('calendarReminders.tooltipOn', { lead: leadLabel(settings.value.leadMin) })
    : t('calendarReminders.tooltipOff'),
)

async function save(key: keyof ReminderSettingsRaw, value: string) {
  try {
    await store.saveReminderSetting(key, value)
  } catch (e) {
    toastError(e, { summary: t('errors.settings.saveFailed') })
  }
}

function openPopover() {
  open.value = true
}

/** For the narrow window's ⋯ menu, which opens the same popover. */
defineExpose({ openPopover })
</script>

<template>
  <div ref="wrap" class="relative shrink-0">
    <!-- A narrow window opens it from its ⋯ menu (openPopover), which takes the bell's place:
         the panel still drops below it and focus comes back to it on close. -->
    <slot name="trigger">
      <Button
        variant="outline"
        size="icon"
        :class="open ? 'bg-accent text-foreground' : ''"
        aria-haspopup="dialog"
        :aria-expanded="open"
        :aria-label="t('calendarReminders.bell')"
        :title="tooltip"
        @click="open = !open"
      >
        <Bell v-if="settings.enabled" class="h-3.5 w-3.5" aria-hidden="true" />
        <BellOff v-else class="h-3.5 w-3.5" aria-hidden="true" />
      </Button>
    </slot>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('calendarReminders.bell')"
      class="absolute right-0 top-full z-50 mt-2 flex w-72 max-w-[calc(100vw-2rem)] flex-col gap-3 rounded-lg border border-popover-border bg-popover p-3 shadow-xl shadow-black/30"
    >
      <h3 class="text-sm font-semibold text-foreground">{{ t('calendarReminders.bell') }}</h3>

      <div class="flex items-center gap-2">
        <label :for="`${uid}-on`" class="flex min-w-0 flex-1 cursor-pointer items-center gap-2">
          <Checkbox
            :id="`${uid}-on`"
            :label="t('calendarReminders.remindBefore')"
            :model-value="settings.enabled"
            @update:model-value="v => save(REMINDER_ENABLED_SETTING, v ? '1' : '0')"
          />
          <span class="text-sm text-foreground" aria-hidden="true">{{ t('calendarReminders.remindBefore') }}</span>
        </label>
        <AppSelect
          :model-value="String(settings.leadMin)"
          :options="leadOptions"
          size="sm"
          class="w-28"
          :disabled="!settings.enabled"
          :aria-label="t('calendarReminders.remindBefore')"
          @update:model-value="v => save(REMINDER_LEAD_SETTING, v)"
        />
      </div>

      <label :for="`${uid}-all-day`" class="flex items-center gap-2" :class="settings.enabled ? 'cursor-pointer' : ''">
        <Checkbox
          :id="`${uid}-all-day`"
          :label="t('calendarReminders.allDay')"
          :model-value="settings.allDay"
          :disabled="!settings.enabled"
          @update:model-value="v => save(REMIND_ALL_DAY_SETTING, v ? '1' : '0')"
        />
        <span class="text-sm" :class="settings.enabled ? 'text-foreground' : 'text-muted-foreground'" aria-hidden="true">
          {{ t('calendarReminders.allDay') }}
        </span>
      </label>

      <Banner v-if="blocked" tone="destructive">
        {{ t('calendarReminders.blocked') }}
        <button
          v-if="isMac"
          type="button"
          class="ml-1 cursor-pointer font-medium text-primary underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring rounded-sm"
          @click="openLink(MACOS_NOTIFICATION_SETTINGS_URL, 'calendarReminders.openSettings')"
        >
          {{ t('calendarReminders.openSettings') }}
        </button>
      </Banner>
    </div>
  </div>
</template>
