<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { intlLocale } from '@/lib/dateValue'
import { useActivatedRefresh } from '@/composables/useActivatedRefresh'
import { useRouter } from 'vue-router'
import { CalendarDays, Pin, PinOff } from 'lucide-vue-next'
import { emit as emitEvent } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useFloatingWindow } from '@/composables/useFloatingWindow'
import { CALENDAR_PATH, CALENDAR_WINDOW_OPEN_ROUTE, calendarTarget, type CalendarWindowOpenRoute } from '@/lib/calendarWindow'
import { Button, BetaBadge, PageHeader, Spinner } from '@/components/ui'
import { useGoogleCalendarStore, type CalEvent } from '@/stores/googleCalendar'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { isAuthError } from '@/stores/googleCalendar'
import CalendarWeekGrid from '@/components/calendar/CalendarWeekGrid.vue'
import CalendarMonthGrid from '@/components/calendar/CalendarMonthGrid.vue'
import EventEditorModal from '@/components/calendar/EventEditorModal.vue'
import CalendarHeaderControls from '@/components/calendar/CalendarHeaderControls.vue'
import CalendarErrorBanner from '@/components/calendar/CalendarErrorBanner.vue'
import CalendarOptionsPopover from '@/components/calendar/CalendarOptionsPopover.vue'
import EventDetailDrawer from '@/components/calendar/EventDetailDrawer.vue'
import DayEventsModal from '@/components/calendar/DayEventsModal.vue'
import DetachButton from '@/components/app/DetachButton.vue'
import MergeBackButton from '@/components/app/MergeBackButton.vue'
import { useCalendarKeys } from '@/composables/useCalendarKeys'

// Named explicitly: <KeepAlive :include> in App.vue matches on component name,
// and an inferred name is a build detail that minification can change.
defineOptions({ name: 'CalendarView' })

const props = withDefaults(defineProps<{
  /** Rendered in its own OS window (CalendarWindow): no router of the app and
   *  no KeepAlive — routes go to the main window, data resyncs on focus. */
  standalone?: boolean
}>(), { standalone: false })

const store = useGoogleCalendarStore()
const appSettings = useAppSettingsStore()
const { t, locale } = useI18n()
const router = useRouter()

// Map the app locale to a JS BCP-47 tag so Intl date formatting (weekday /
// month names) localizes together with the rest of the UI copy.
const jsLocale = computed(() => intlLocale(locale.value))
const { confirm } = useConfirm()
const { toast } = useToast()

onMounted(async () => {
  await store.fetchAccounts()
  if (store.accounts.length) {
    await store.fetchEvents()
    void store.fetchCalendars()
  }
})

// Cached by <KeepAlive> (App.vue). Events are the part that goes stale — they
// change outside the app — so re-pull them on return. The visible month stays
// where the user left it; only the data underneath is refreshed. Accounts and
// calendar list are re-read too in case one was connected in Settings meanwhile.
useActivatedRefresh(async () => {
  await store.fetchAccounts()
  if (!store.accounts.length) return
  await store.fetchEvents()
  void store.fetchCalendars()
})

// Standalone window: same window-priority behaviour as the other pop-outs
// (on top while focused, or pinned), and resync on focus instead of on
// KeepAlive activation. fetchEvents is TTL-cached, so focusing back and forth
// costs nothing until the cache goes stale.
const floating = props.standalone ? useFloatingWindow() : null
let unlistenFocus: (() => void) | null = null
if (props.standalone) {
  onMounted(async () => {
    try {
      unlistenFocus = await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (!focused || store.loading || !store.accounts.length) return
        void store.fetchEvents()
      })
    } catch {
      /* outside the Tauri shell */
    }
  })
  onBeforeUnmount(() => unlistenFocus?.())
}

// ── Event editor (create / edit) ──
const editorOpen = ref(false)
const editorMode = ref<'create' | 'edit'>('create')
const editorEvent = ref<CalEvent | null>(null)
const editorDefaultStart = ref<Date | null>(null)

const hasWritableCalendar = computed(() => store.writableCalendars.length > 0)

const canEditSelected = computed(
  () =>
    !!selected.value &&
    store.writableCalendars.some(
      c =>
        c.account_id === selected.value!.account_id &&
        c.calendar_id === selected.value!.calendar_id,
    ),
)

function openCreate(defaultStart?: Date) {
  editorMode.value = 'create'
  editorEvent.value = null
  editorDefaultStart.value = defaultStart ?? null
  editorOpen.value = true
}

useCalendarKeys(action => {
  // The event detail drawer is open: ←/→/N must not move the week or open a form behind it.
  if (!store.accounts.length || detailOpen.value) return
  if (action === 'prev') store.step(-1)
  else if (action === 'next') store.step(1)
  else if (action === 'today') store.today()
  else if (action === 'week') store.setViewMode('week')
  else if (action === 'month') store.setViewMode('month')
  else if (hasWritableCalendar.value && !editorOpen.value) openCreate()
})

/** Empty-cell click from a grid — only when a writable calendar exists. */
function onGridCreate(start: Date) {
  if (!hasWritableCalendar.value) return
  openCreate(start)
}

function openEdit() {
  if (!selected.value) return
  editorMode.value = 'edit'
  editorEvent.value = selected.value
  editorDefaultStart.value = null
  detailOpen.value = false
  editorOpen.value = true
}

async function confirmDelete() {
  const ev = selected.value
  if (!ev) return
  const ok = await confirm({
    title: t('calendar.view.deleteTitle'),
    message: t('calendar.view.deleteMessage', { name: ev.title || t('calendar.noTitle') }),
    confirmLabel: t('common.delete'),
    cancelLabel: t('common.cancel'),
    variant: 'destructive',
  })
  if (!ok) return
  try {
    await store.deleteEvent(ev.account_id, ev.calendar_id, ev.id)
    toast.success(t('calendar.view.deleteSuccess'))
    detailOpen.value = false
  } catch (e) {
    const msg = String(e)
    toast.error(
      isAuthError(msg)
        ? t('calendar.view.deleteAuthError')
        : t('calendar.view.deleteFailed', { msg: backendErrorText(e, t) }),
    )
  }
}

// App/target language for auto-translate (from Settings → Translate).
const targetLang = computed(() => appSettings.settings?.translate_target_lang || 'vi')

// Re-translate when the event set changes (fetch / navigation) while on.
watch(
  () => [store.events, store.autoTranslate] as const,
  () => { if (store.autoTranslate) void store.translateVisible(targetLang.value) },
)

// Range label for the toolbar.
const rangeLabel = computed(() => {
  const { start } = store.rangeBounds
  if (store.viewMode === 'month') {
    return store.anchorDate.toLocaleDateString(jsLocale.value, { month: 'long', year: 'numeric' })
  }
  const end = new Date(start)
  end.setDate(end.getDate() + 6)
  const fmt = (d: Date) => d.toLocaleDateString(jsLocale.value, { month: 'short', day: 'numeric' })
  return `${fmt(start)} – ${fmt(end)}, ${end.getFullYear()}`
})

const visibleCount = computed(() => store.visibleEvents.length)

// ── Event detail drawer ──
const selected = ref<CalEvent | null>(null)
const detailOpen = ref(false)
function openEvent(ev: CalEvent) {
  selected.value = ev
  detailOpen.value = true
}

// ── "All events for a day" modal (month view "+N more") ──
const dayModalOpen = ref(false)
const dayModalDate = ref<Date | null>(null)
const dayModalEvents = ref<CalEvent[]>([])

function onMoreClick(p: { date: Date; events: CalEvent[] }) {
  dayModalDate.value = p.date
  dayModalEvents.value = p.events
  dayModalOpen.value = true
}

function pickDayEvent(ev: CalEvent) {
  dayModalOpen.value = false
  openEvent(ev)
}

// A reminder click asks us to open a specific event's detail drawer. `immediate`
// covers the case where the click routed here and this view is mounting fresh.
watch(
  () => store.requestedEvent,
  (ev) => {
    if (!ev) return
    openEvent(ev)
    void store.fetchEvents() // refresh the grid for the event's period
    store.clearRequestedEvent()
  },
  { immediate: true },
)

// Settings live in the main window.
function goSettings() {
  if (props.standalone) {
    emitEvent(CALENDAR_WINDOW_OPEN_ROUTE, { path: '/settings' } satisfies CalendarWindowOpenRoute).catch(() => {})
    return
  }
  router.push('/settings')
}
</script>

<template>
  <div class="flex flex-col h-full">
    <!-- Header: title + current range (left), settings popover (right) -->
    <PageHeader :title="t('calendar.title')" :count="store.accounts.length ? visibleCount : null">
      <template #meta>
        <BetaBadge />
        <span v-if="store.accounts.length" class="text-md font-medium text-muted-foreground truncate">
          {{ rangeLabel }}
        </span>
      </template>
      <template #actions>
        <Spinner v-if="store.loading" tone="muted" size="md" />

        <template v-if="store.accounts.length">
          <CalendarHeaderControls :can-create="hasWritableCalendar" @create="openCreate()" />
        </template>

        <!-- Standalone window: pin on top (same control as the PR Inbox window) -->
        <Button
          v-if="floating"
          :variant="floating.pinned.value ? 'primary' : 'outline'"
          size="icon"
          :aria-pressed="floating.pinned.value"
          :title="floating.pinned.value ? t('item.unpin') : t('item.pin')"
          :aria-label="floating.pinned.value ? t('item.unpin') : t('item.pin')"
          @click="floating.togglePin()"
        >
          <component :is="floating.pinned.value ? Pin : PinOff" class="h-3.5 w-3.5" />
        </Button>

        <MergeBackButton v-if="standalone" screen="calendar" :path="CALENDAR_PATH" />
        <DetachButton v-else :target="calendarTarget" />

        <!-- Settings popover -->
        <CalendarOptionsPopover v-if="store.accounts.length" :target-lang="targetLang" />
      </template>
    </PageHeader>

    <CalendarErrorBanner @reconnect="goSettings" />

    <!-- Empty state -->
    <div
      v-if="!store.accounts.length"
      class="flex-1 flex flex-col items-center justify-center gap-3 text-muted-foreground"
    >
      <CalendarDays class="h-10 w-10 opacity-40" />
      <p class="text-sm">{{ t('calendar.noAccount') }}</p>
      <Button size="sm" @click="goSettings">{{ t('calendar.connectInSettings') }}</Button>
    </div>

    <!-- Grid -->
    <div v-else class="flex-1 min-h-0">
      <CalendarWeekGrid
        v-if="store.viewMode === 'week'"
        :anchor-date="store.anchorDate"
        :events="store.displayEvents"
        :color-for="store.colorFor"
        :show-lunar="store.lunarEnabled"
        @select="openEvent"
        @create-at="onGridCreate"
      />
      <CalendarMonthGrid
        v-else
        :anchor-date="store.anchorDate"
        :events="store.displayEvents"
        :color-for="store.colorFor"
        :show-lunar="store.lunarEnabled"
        @select="openEvent"
        @more-click="onMoreClick"
        @create-at="onGridCreate"
      />
    </div>

    <!-- Detail drawer -->
    <EventDetailDrawer
      :event="selected"
      :open="detailOpen"
      :can-edit="canEditSelected"
      :target-lang="targetLang"
      @close="detailOpen = false"
      @edit="openEdit"
      @delete="confirmDelete"
    />

    <!-- All events for a day (month view "+N more") -->
    <DayEventsModal
      :open="dayModalOpen"
      :date="dayModalDate"
      :events="dayModalEvents"
      @close="dayModalOpen = false"
      @pick="pickDayEvent"
    />

    <!-- Event editor (create / edit) -->
    <EventEditorModal
      :open="editorOpen"
      :mode="editorMode"
      :event="editorEvent"
      :default-start="editorDefaultStart"
      @close="editorOpen = false"
    />
  </div>
</template>
