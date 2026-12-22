<script setup lang="ts">
// "Pick date & time…" of the Snooze menu (TU-11). Mounted once in App.vue, so it
// outlives the dropdown that opened it in every host (History, Board, header, a
// session window). A time not in the future cannot be saved.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, Modal, TimePicker } from '@/components/ui'
import DatePicker from '@/components/ui/DatePicker.vue'
import { useSnoozePicker, useSnoozeRun } from '@/composables/useSnoozeRun'
import { customSnoozeAt, isFutureSnooze, MORNING_HOUR } from '@/lib/snooze'
import { localYmd } from '@/lib/dateFormat'

const { t } = useI18n()
const { pickerRunId, closePicker } = useSnoozePicker()
const { snoozeRun } = useSnoozeRun()

const date = ref('')
const time = ref('')
const today = ref('')
const saving = ref(false)

// Every time it opens: tomorrow morning, like the menu's "Tomorrow".
watch(pickerRunId, (runId) => {
  if (!runId) return
  const now = new Date()
  today.value = localYmd(now)
  date.value = localYmd(new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1))
  time.value = `${String(MORNING_HOUR).padStart(2, '0')}:00`
})

const at = computed(() => customSnoozeAt(date.value, time.value))
// Read the clock on every edit; Save reads it again.
const valid = computed(() => isFutureSnooze(at.value, new Date()))

async function save() {
  const runId = pickerRunId.value
  const when = at.value
  if (!runId || saving.value || !isFutureSnooze(when, new Date())) return
  saving.value = true
  try {
    if (await snoozeRun(runId, when)) closePicker()
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Modal :open="pickerRunId !== null" :title="t('snooze.picker.title')" size="sm" @close="closePicker()">
    <div class="space-y-2 px-4 py-4">
      <div class="flex w-full items-start gap-2">
        <DatePicker v-model="date" class="min-w-0 flex-1" :min="today" :placeholder="t('snooze.picker.date')" />
        <TimePicker v-model="time" class="shrink-0" :clearable="false" :aria-label="t('snooze.picker.time')" />
      </div>
      <p v-if="!valid" class="text-2xs text-destructive" role="alert">{{ t('snooze.picker.notFuture') }}</p>
    </div>
    <template #footer>
      <Button variant="ghost" :disabled="saving" @click="closePicker()">{{ t('snooze.picker.cancel') }}</Button>
      <Button variant="primary" :disabled="!valid || saving" @click="save">{{ t('snooze.picker.save') }}</Button>
    </template>
  </Modal>
</template>
