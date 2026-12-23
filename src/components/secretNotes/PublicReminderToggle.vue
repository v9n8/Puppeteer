<script setup lang="ts">
// A secret note's "Public deadline reminder" switch, under its Deadline (SecretNoteDetail,
// only while the note has one), with the line that says what turning it on gives away.
// Controlled: shows `checked`, emits `toggle`; the host saves a saved note at once and
// flips a new note's draft.
import { useI18n } from 'vue-i18n'
import { ToggleSwitch } from '@/components/ui'

defineProps<{ checked: boolean }>()
const emit = defineEmits<{ toggle: [] }>()

const { t } = useI18n()
</script>

<template>
  <div class="space-y-1 pt-1">
    <div class="flex items-center gap-2 text-xs">
      <ToggleSwitch :checked="checked" :label="t('secretNotes.publicReminder')" @toggle="emit('toggle')" />
      <span>{{ t('secretNotes.publicReminder') }}</span>
    </div>
    <p class="text-2xs leading-relaxed text-muted-foreground">{{ t('secretNotes.publicReminderHint') }}</p>
  </div>
</template>
