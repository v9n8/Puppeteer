<script setup lang="ts">
// A note's deadline: a date and an optional time. The time needs a date, so its field is
// off without one, and clearing the date clears the time too (the backend rule,
// src-tauri/src/note_work.rs). Every change emits both keys. It fills its row: the
// date stretches, the time keeps TimePicker's own 112 px.
import { useI18n } from 'vue-i18n'
import DatePicker from '@/components/ui/DatePicker.vue'
import TimePicker from '@/components/ui/TimePicker.vue'

const props = withDefaults(defineProps<{
  dueDate: string | null
  dueTime: string | null
  disabled?: boolean
}>(), {
  disabled: false,
})

const emit = defineEmits<{ change: [value: { due_date: string | null; due_time: string | null }] }>()

const { t } = useI18n()

function setDate(value: string) {
  if (!value) emit('change', { due_date: null, due_time: null })
  else if (value !== props.dueDate) emit('change', { due_date: value, due_time: props.dueTime })
}

function setTime(value: string) {
  if (!props.dueDate) return
  const time = value || null
  if (time !== props.dueTime) emit('change', { due_date: props.dueDate, due_time: time })
}
</script>

<template>
  <div class="flex w-full items-start gap-2">
    <DatePicker
      class="min-w-0 flex-1"
      :model-value="dueDate ?? ''"
      :disabled="disabled"
      :placeholder="t('noteFields.date')"
      :aria-label="t('noteFields.date')"
      clearable
      @update:model-value="setDate"
    />
    <TimePicker
      class="shrink-0"
      :model-value="dueTime ?? ''"
      :disabled="disabled || !dueDate"
      :aria-label="t('noteFields.time')"
      @update:model-value="setTime"
    />
  </div>
</template>
