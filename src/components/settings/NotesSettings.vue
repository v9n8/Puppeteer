<script setup lang="ts">
// Settings → General › "Notes": how long before a note's deadline it is reminded
// (`notes.reminder_lead_minutes`, components/NoteReminder.vue). Travels with a
// backup; a remote desktop may set it. The reminders themselves are switched on
// the Features page (`productivity.note_reminders`).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { StickyNote } from 'lucide-vue-next'
import { AppSelect, Card } from '@/components/ui'
import { REMINDER_LEADS, parseLeadMinutes } from '@/lib/noteReminders'
import { useFeaturesStore } from '@/stores/features'
import { useSettingsForm } from './useSettingsForm'
import SettingsRow from './SettingsRow.vue'

const KEY = 'notes.reminder_lead_minutes'

const { t } = useI18n()
const { settings } = useSettingsForm()
const features = useFeaturesStore()

const options = computed(() => REMINDER_LEADS.map((m) => ({ value: String(m), label: t(`noteReminders.leads.l${m}`) })))
// A missing or unknown stored value shows as what the reminders use (15).
const lead = computed({
  get: () => String(parseLeadMinutes(settings.value[KEY])),
  set: (v: string) => { settings.value[KEY] = v },
})
</script>

<template>
  <Card body-class="p-4 space-y-3">
    <template #header>
      <StickyNote class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('noteReminders.section') }}</span>
    </template>

    <SettingsRow search-id="notes-reminderLead" :label="t('noteReminders.lead')">
      <AppSelect v-model="lead" size="sm" :options="options" :disabled="!features.isOn('productivity.note_reminders')" />
    </SettingsRow>
    <p class="text-2xs leading-relaxed text-muted-foreground">{{ t('noteReminders.dateOnlyHint') }}</p>
    <p class="text-2xs leading-relaxed text-muted-foreground">{{ t('noteReminders.secretHint') }}</p>
  </Card>
</template>
