<script setup lang="ts">
// Quick create, opened by a double-click (or Enter) on an empty slot of a grid and
// anchored at that slot: a title, the time line and the calendar it goes to, then
// "More details" (the full editor, keeping the typed title) or "Create". One hour; the
// calendar is the last one used while still writable (lib/calendarQuickCreate.ts) and
// is changed in the editor. Esc / a click outside close it; Esc and Create hand focus
// back to the slot.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PopoverRoot, PopoverAnchor, PopoverPortal, PopoverContent } from 'radix-vue'
import { Button, Input } from '@/components/ui'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useGoogleCalendarStore } from '@/stores/googleCalendar'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { WEEKDAY_KEYS } from '@/lib/calendarGrid'
import { dayMonthParams, hhmm } from '@/lib/calendarViews'
import {
  LAST_CALENDAR_SETTING, quickCreateDefaultCalendar, quickCreatePayload, quickCreateRange, splitCalendarKey,
} from '@/lib/calendarQuickCreate'
import { enterUnlessIme } from '@/lib/imeKey'
import * as s from '@/components/ui/calendarStyles'

const props = defineProps<{
  /** The slot asked for; null = closed. */
  request: { start: Date; anchor: HTMLElement } | null
}>()

const emit = defineEmits<{
  close: []
  moreDetails: [payload: { start: Date; title: string; calendar: string }]
}>()

const store = useGoogleCalendarStore()
const appSettings = useAppSettingsStore()
const { t } = useI18n()
const { toast } = useToast()

const title = ref('')
const saving = ref(false)
watch(() => props.request, () => { title.value = '' })

const range = computed(() => (props.request ? quickCreateRange(props.request.start) : null))
const whenText = computed(() => {
  const r = range.value
  if (!r) return ''
  return t('calendarViews.quickCreate.when', {
    dow: t(`calendar.week.${WEEKDAY_KEYS[r.start.getDay()]}`),
    date: t('calendarViews.dayMonth', dayMonthParams(r.start)),
    start: hhmm(r.start),
    end: hhmm(r.end),
  })
})

// Read loosely: the settings type lists the key only once the backend declares it; until
// then it reads as unset and the default below applies.
const lastCalendar = computed(() => {
  const settings: Partial<Record<string, string>> = { ...appSettings.settings }
  return settings[LAST_CALENDAR_SETTING]
})
const calendarKey = computed(() => quickCreateDefaultCalendar(store.writableCalendars, lastCalendar.value, store.accounts))
const calendar = computed(() => {
  const key = splitCalendarKey(calendarKey.value)
  return key ? store.writableCalendars.find(c => c.account_id === key.accountId && c.calendar_id === key.calendarId) ?? null : null
})

const LOCAL_TZ = Intl.DateTimeFormat().resolvedOptions().timeZone

// Esc and Create give focus back to the slot; a click elsewhere leaves it where the user put it.
let refocus = false
function close() {
  const anchor = props.request?.anchor
  emit('close')
  if (refocus && anchor?.isConnected) anchor.focus()
  refocus = false
}

async function create() {
  const r = range.value
  const cal = calendar.value
  if (!r || !cal || saving.value) return
  saving.value = true
  try {
    await store.createEvent(cal.account_id, cal.calendar_id, quickCreatePayload(title.value, r, LOCAL_TZ))
    toast.success(t('calendar.editor.createSuccess'))
    refocus = true
    close()
  } catch (e) {
    // Same as the editor: a coded error reads as a sentence, its raw detail on the second line.
    // The popover stays open with the typed title.
    const msg = backendErrorText(e, t)
    toast.error(t('calendar.editor.saveFailed', { msg }), undefined, undefined, msg === String(e) ? undefined : String(e))
  } finally {
    saving.value = false
  }
}

function moreDetails() {
  const r = range.value
  if (!r) return
  emit('moreDetails', { start: r.start, title: title.value, calendar: calendarKey.value })
}

function onOpenChange(open: boolean) {
  if (!open) close()
}
</script>

<template>
  <PopoverRoot v-if="request" :open="true" @update:open="onOpenChange">
    <PopoverAnchor :element="request.anchor" />
    <PopoverPortal>
      <PopoverContent
        side="right"
        align="start"
        :side-offset="6"
        :collision-padding="8"
        :aria-label="t('calendarViews.quickCreate.label')"
        :class="[s.popoverContent, 'flex w-72 flex-col gap-2']"
        @escape-key-down="refocus = true"
        @close-auto-focus.prevent
      >
        <Input
          v-model="title"
          size="sm"
          :aria-label="t('calendarViews.quickCreate.title')"
          :placeholder="t('calendarViews.quickCreate.title')"
          @keydown.enter="(e: KeyboardEvent) => enterUnlessIme(e, () => void create())"
        />
        <p class="text-xs text-muted-foreground tabular-nums">{{ whenText }}</p>
        <p v-if="calendar" class="flex min-w-0 items-center gap-1.5 text-xs text-foreground">
          <span class="h-2 w-2 shrink-0 rounded-full" aria-hidden="true" :style="{ backgroundColor: store.colorFor(calendar.account_id) }" />
          <span class="truncate">{{ calendar.summary || calendar.calendar_id }}</span>
        </p>
        <div class="mt-1 flex justify-end gap-2">
          <Button variant="outline" size="sm" @click="moreDetails">{{ t('calendarViews.quickCreate.moreDetails') }}</Button>
          <Button variant="primary" size="sm" :disabled="saving || !calendar" @click="create">{{ t('calendarViews.quickCreate.create') }}</Button>
        </div>
      </PopoverContent>
    </PopoverPortal>
  </PopoverRoot>
</template>
