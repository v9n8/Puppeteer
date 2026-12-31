<script setup lang="ts">
// All events of one day, opened from the month view's "+N more".
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { intlLocale } from '@/lib/dateValue'
import { Modal } from '@/components/ui'
import { useGoogleCalendarStore, type CalEvent } from '@/stores/googleCalendar'
import { parseEventTime } from '@/lib/calendar'
import { isDeclined } from '@/lib/calendarRsvp'

const props = defineProps<{ open: boolean; date: Date | null; events: CalEvent[] }>()
const emit = defineEmits<{ close: []; pick: [ev: CalEvent] }>()

const store = useGoogleCalendarStore()
const { t, locale } = useI18n()

const jsLocale = computed(() => intlLocale(locale.value))

const dayModalTitle = computed(() =>
  props.date
    ? props.date.toLocaleDateString(jsLocale.value, {
        weekday: 'long', day: 'numeric', month: 'long', year: 'numeric',
      })
    : '',
)

function eventTimeShort(ev: CalEvent): string {
  const p = parseEventTime(ev)
  if (p.allDay) return t('calendar.view.allDay')
  return `${String(p.start.getHours()).padStart(2, '0')}:${String(p.start.getMinutes()).padStart(2, '0')}`
}
</script>

<template>
  <Modal :open="open" :title="dayModalTitle" size="sm" @close="emit('close')">
    <div class="flex flex-col gap-1 p-1 max-h-[60vh] overflow-auto">
      <button
        v-for="ev in events"
        :key="ev.id + ev.calendar_id"
        type="button"
        class="flex items-center gap-2.5 rounded-lg px-2.5 py-2 text-left cursor-pointer hover:bg-accent transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="isDeclined(ev) && 'opacity-60 line-through'"
        @click="emit('pick', ev)"
      >
        <span
          class="h-2.5 w-2.5 shrink-0 rounded-full"
          :style="{ backgroundColor: store.colorFor(ev.account_id) }"
        />
        <span class="w-14 shrink-0 text-xs tabular-nums text-muted-foreground">{{ eventTimeShort(ev) }}</span>
        <span class="min-w-0 flex-1 truncate text-sm text-foreground">{{ store.translated(ev.title) || t('calendar.noTitle') }}</span>
      </button>
    </div>
  </Modal>
</template>
