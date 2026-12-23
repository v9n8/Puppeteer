<script setup lang="ts">
// "Options" button + popover of the Notes screen header (main window and the Notes
// window): how long before a note's deadline it is reminded (`notes.reminder_lead_minutes`,
// read by components/NoteReminder.vue and the backend; travels with a backup). Built like
// PrInboxDisplayPopover so view options look the same on every screen. The choices are a
// radio list rather than an AppSelect: the select's teleported menu sits outside the panel,
// so picking an option would count as an outside click and close the popover.
//
// The reminders themselves are switched in Settings › Features (`productivity.note_reminders`);
// while they are off the choices are disabled and a link goes there. The Notes window has no
// router of this app, so it asks the main window to open Settings (SCREEN_OPEN_ROUTE).
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { emit as emitEvent } from '@tauri-apps/api/event'
import { onClickOutside } from '@vueuse/core'
import { Check, SlidersHorizontal } from 'lucide-vue-next'
import { Button, DropdownLabel } from '@/components/ui'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { useToast } from '@/composables/useToast'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useFeaturesStore } from '@/stores/features'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { SCREEN_OPEN_ROUTE, type ScreenOpenRoute } from '@/lib/detachedScreens'
import { settingsHref, settingsLocation } from '@/lib/settingsSections'
import { REMINDER_LEADS, REMINDER_LEAD_SETTING, parseLeadMinutes, type ReminderLead } from '@/lib/noteReminders'

const props = defineProps<{
  /** Same values as NotesWorkspace: picks the trigger size and how the Settings link opens. */
  mode: 'main' | 'window'
}>()

const { t } = useI18n()
const router = useRouter()
const appSettings = useAppSettingsStore()
const features = useFeaturesStore()
const { toast } = useToast()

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

watch(open, (isOpen) => { if (isOpen) void appSettings.ensureLoaded().catch(() => {}) })
// A missing or unknown stored value shows as what the reminders use (15).
const lead = computed(() => parseLeadMinutes(appSettings.settings?.[REMINDER_LEAD_SETTING]))
const remindersOn = computed(() => features.isOn('productivity.note_reminders'))

// An app setting shared by every window: shown at once, reloaded if the write fails.
async function setLead(m: ReminderLead) {
  if (!remindersOn.value || m === lead.value) return
  const value = String(m)
  if (appSettings.settings) appSettings.settings[REMINDER_LEAD_SETTING] = value
  try {
    await invoke('update_setting', { key: REMINDER_LEAD_SETTING, value })
    void appSettings.notifyChanged([REMINDER_LEAD_SETTING])
  } catch (e) {
    await appSettings.refresh().catch(() => {})
    toast.error(errorText(e, t))
  }
}

function openFeatures() {
  open.value = false
  const path = settingsHref(settingsLocation({ section: 'features' }))
  if (props.mode === 'window') void emitEvent(SCREEN_OPEN_ROUTE, { path } satisfies ScreenOpenRoute)
  else router.push(path).catch(() => {})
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
      :title="t('noteReminders.options')"
      :aria-label="t('noteReminders.options')"
      @click="open = !open"
    >
      <SlidersHorizontal class="h-4 w-4" aria-hidden="true" />
      <span class="max-[901px]:hidden">{{ t('noteReminders.options') }}</span>
    </Button>
    <Button
      v-else
      variant="ghost"
      size="icon-sm"
      :class="open ? 'bg-accent text-foreground' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :title="t('noteReminders.options')"
      :aria-label="t('noteReminders.options')"
      @click="open = !open"
    >
      <SlidersHorizontal class="h-3.5 w-3.5" aria-hidden="true" />
    </Button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('noteReminders.options')"
      class="absolute right-0 top-full z-50 mt-2 max-h-[70vh] w-64 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border border-border/60 bg-popover p-3 shadow-xl shadow-black/30"
    >
      <DropdownLabel class="mb-1.5">{{ t('noteReminders.lead') }}</DropdownLabel>
      <div ref="leadGroup" role="radiogroup" :aria-label="t('noteReminders.lead')">
        <button
          v-for="m in REMINDER_LEADS"
          :key="m"
          type="button"
          role="radio"
          :aria-checked="lead === m"
          :tabindex="lead === m ? 0 : -1"
          :disabled="!remindersOn"
          :aria-disabled="!remindersOn || undefined"
          class="flex w-full items-center gap-2 rounded-md px-1.5 py-1 text-left text-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :class="[
            lead === m ? 'text-foreground font-medium' : 'text-muted-foreground',
            remindersOn ? 'cursor-pointer hover:bg-accent/60' : 'cursor-not-allowed opacity-50',
          ]"
          @click="setLead(m)"
          @keydown="onRadioKey($event, REMINDER_LEADS, m, setLead, leadGroup)"
        >
          <span class="min-w-0 flex-1 truncate">{{ t(`noteReminders.leads.l${m}`) }}</span>
          <Check v-if="lead === m" class="h-4 w-4 shrink-0 text-primary" />
        </button>
      </div>

      <div v-if="!remindersOn" class="mt-2 space-y-1">
        <p class="text-xs text-muted-foreground">{{ t('noteReminders.offNotice') }}</p>
        <button
          type="button"
          class="cursor-pointer rounded-sm text-xs text-primary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="openFeatures"
        >
          {{ t('noteReminders.turnOn') }}
        </button>
      </div>

      <div class="mt-3 space-y-1.5 border-t border-border/60 pt-3">
        <p class="text-2xs leading-relaxed text-muted-foreground">{{ t('noteReminders.dateOnlyHint') }}</p>
        <p class="text-2xs leading-relaxed text-muted-foreground">{{ t('noteReminders.secretHint') }}</p>
      </div>
    </div>
  </div>
</template>
