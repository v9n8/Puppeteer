<script setup lang="ts">
// Reminder button + popover of the Notes screen header (main window and the Notes
// window): how long before a note's deadline it is reminded, or Off
// (`notes.reminder_lead_minutes`, read by components/NoteReminder.vue; travels with a backup).
// The button shows the lead in effect so it can be read without opening it: the full label
// in a wide main header, the short one when it is under 50rem and in the Notes window; its aria-label
// and title are always the full label. Off is stored as `off` in the same setting and stops
// every note reminder (App.vue does not mount the scheduler then). Built like
// PrInboxDisplayPopover so view options look the same on every screen. The choices are a
// radio list rather than an AppSelect: the select's teleported menu sits outside the panel,
// so picking an option would count as an outside click and close the popover.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { Bell, BellOff, Check } from 'lucide-vue-next'
import { Button, DropdownLabel } from '@/components/ui'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useAppSettingsStore } from '@/stores/appSettings'
import { invoke } from '@/lib/tauri'
import {
  REMINDER_LEAD_CHOICES,
  REMINDER_LEAD_SETTING,
  REMINDER_OFF,
  leadLabelKeys,
  parseLeadSetting,
  type ReminderLeadSetting,
} from '@/lib/noteReminders'
import { logIgnored } from '@/lib/globalErrors'

defineProps<{
  /** Same values as NotesWorkspace: picks the trigger size and which label it shows. */
  mode: 'main' | 'window'
}>()

const { t } = useI18n()
const appSettings = useAppSettingsStore()
const { toastError } = useFeatureErrorToast()

const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const leadGroup = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => { open.value = false })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

// Radio group: roving tabindex (only the checked radio is tabbable); arrow keys move the
// selection and focus, wrapping around, like native radios.
function onRadioKey<T>(
  e: KeyboardEvent,
  options: readonly T[],
  current: T,
  select: (value: T) => unknown,
  group: HTMLElement | null,
) {
  const step = e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1
    : e.key === 'ArrowUp' || e.key === 'ArrowLeft' ? -1
      : 0
  const n = options.length
  let next: number
  if (step !== 0) next = (options.indexOf(current) + step + n) % n
  else if (e.key === 'Home') next = 0
  else if (e.key === 'End') next = n - 1
  else return
  e.preventDefault()
  select(options[next])
  group?.querySelectorAll<HTMLElement>('[role="radio"]')[next]?.focus()
}

watch(open, (isOpen) => { if (isOpen) void appSettings.ensureLoaded().catch((err) => logIgnored('notesOptions.settings', err)) })
// A missing or unknown stored value shows as what the reminders use (15).
const setting = computed(() => parseLeadSetting(appSettings.settings?.[REMINDER_LEAD_SETTING]))
const labels = computed(() => leadLabelKeys(setting.value))

// An app setting shared by every window: shown at once, reloaded if the write fails.
async function setLead(m: ReminderLeadSetting) {
  if (m === setting.value) return
  const value = String(m)
  if (appSettings.settings) appSettings.settings[REMINDER_LEAD_SETTING] = value
  try {
    await invoke('update_setting', { key: REMINDER_LEAD_SETTING, value })
    void appSettings.notifyChanged([REMINDER_LEAD_SETTING])
  } catch (e) {
    await appSettings.refresh().catch((err) => logIgnored('notesOptions.saveRollback', err))
    toastError(e, { summary: t('errors.settings.saveFailed') })
  }
}
</script>

<template>
  <div ref="wrap" class="relative shrink-0">
    <Button
      v-if="mode === 'main'"
      variant="outline"
      size="sm"
      :class="open ? 'bg-accent text-foreground' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :title="t(labels.full)"
      :aria-label="t(labels.full)"
      @click="open = !open"
    >
      <BellOff v-if="setting === REMINDER_OFF" class="h-4 w-4" aria-hidden="true" />
      <Bell v-else class="h-4 w-4" aria-hidden="true" />
      <span class="@max-[50rem]/notesheader:hidden">{{ t(labels.full) }}</span>
      <span class="hidden @max-[50rem]/notesheader:inline">{{ t(labels.short) }}</span>
    </Button>
    <Button
      v-else
      variant="ghost"
      size="xs"
      :class="open ? 'bg-accent text-foreground' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :title="t(labels.full)"
      :aria-label="t(labels.full)"
      @click="open = !open"
    >
      <BellOff v-if="setting === REMINDER_OFF" class="h-3.5 w-3.5" aria-hidden="true" />
      <Bell v-else class="h-3.5 w-3.5" aria-hidden="true" />
      {{ t(labels.short) }}
    </Button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('noteReminders.lead')"
      class="absolute right-0 top-full z-50 mt-2 max-h-[70vh] w-64 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border border-popover-border bg-popover p-3 shadow-xl shadow-black/30"
    >
      <DropdownLabel class="mb-1.5">{{ t('noteReminders.lead') }}</DropdownLabel>
      <div ref="leadGroup" role="radiogroup" :aria-label="t('noteReminders.lead')">
        <button
          v-for="m in REMINDER_LEAD_CHOICES"
          :key="m"
          type="button"
          role="radio"
          :aria-checked="setting === m"
          :tabindex="setting === m ? 0 : -1"
          class="flex w-full cursor-pointer items-center gap-2 rounded-md px-1.5 py-1 text-left text-xs transition-colors hover:bg-accent/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :class="setting === m ? 'text-foreground font-medium' : 'text-muted-foreground'"
          @click="setLead(m)"
          @keydown="onRadioKey($event, REMINDER_LEAD_CHOICES, m, setLead, leadGroup)"
        >
          <span class="min-w-0 flex-1 truncate">{{ t(leadLabelKeys(m).short) }}</span>
          <Check v-if="setting === m" class="h-4 w-4 shrink-0 text-primary" />
        </button>
      </div>

      <div class="mt-3 space-y-1.5 border-t border-border/60 pt-3">
        <p class="text-2xs leading-relaxed text-muted-foreground">{{ t('noteReminders.dateOnlyHint') }}</p>
      </div>
    </div>
  </div>
</template>
