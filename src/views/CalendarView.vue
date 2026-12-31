<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useActivatedRefresh } from '@/composables/useActivatedRefresh'
import { useEventListener } from '@vueuse/core'
import { PanelRight, Pin, PinOff, Plus } from 'lucide-vue-next'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useFloatingWindow } from '@/composables/useFloatingWindow'
import { CALENDAR_PATH, calendarTarget } from '@/lib/calendarWindow'
import { Button, BetaBadge, Drawer, PageHeader, Skeleton } from '@/components/ui'
import { useGoogleCalendarStore, type CalEvent } from '@/stores/googleCalendar'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import CalendarWeekGrid from '@/components/calendar/CalendarWeekGrid.vue'
import CalendarMonthGrid from '@/components/calendar/CalendarMonthGrid.vue'
import CalendarAgenda from '@/components/calendar/CalendarAgenda.vue'
import MonthPickerPopover from '@/components/calendar/MonthPickerPopover.vue'
import QuickCreatePopover from '@/components/calendar/QuickCreatePopover.vue'
import EventEditorModal from '@/components/calendar/EventEditorModal.vue'
import CalendarHeaderControls from '@/components/calendar/CalendarHeaderControls.vue'
import CalendarNavControls from '@/components/calendar/CalendarNavControls.vue'
import CalendarPicker from '@/components/calendar/CalendarPicker.vue'
import CalendarErrorBanner from '@/components/calendar/CalendarErrorBanner.vue'
import CalendarLoadBanner from '@/components/calendar/CalendarLoadBanner.vue'
import CalendarReminderPopover from '@/components/calendar/CalendarReminderPopover.vue'
import EventPanel from '@/components/calendar/EventPanel.vue'
import TodayPanel from '@/components/calendar/TodayPanel.vue'
import CalendarNextCard from '@/components/calendar/CalendarNextCard.vue'
import CalendarMoreMenu from '@/components/calendar/CalendarMoreMenu.vue'
import EventScopeDialog from '@/components/calendar/EventScopeDialog.vue'
import DayEventsModal from '@/components/calendar/DayEventsModal.vue'
import CalendarOnboarding from '@/components/calendar/CalendarOnboarding.vue'
import DetachButton from '@/components/app/DetachButton.vue'
import MergeBackButton from '@/components/app/MergeBackButton.vue'
import { useCalendarKeys } from '@/composables/useCalendarKeys'
import { useCalendarOverlay } from '@/composables/useCalendarOverlay'
import { useCalendarToday } from '@/composables/useCalendarToday'
import { useMinuteClock } from '@/composables/useMinuteClock'
import { viewStorage } from '@/composables/useNoteListView'
import { hasOpenModal } from '@/lib/modalStack'
import { escapeGoesBack, eventKey, panelView, readPanelOpen, reselect, writePanelOpen } from '@/lib/calendarPanel'
import { calendarDisplayState } from '@/lib/calendarSync'
import { deleteOptions, scopeDialogModel, type ScopeChoice } from '@/lib/calendarRecurrence'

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
const { t } = useI18n()
const { toast } = useToast()

// First-run wizard: with no account (once the list is known), or opened to add one.
const onboardingEntry = ref<'screen' | 'add' | null>(null)
const accountsLoaded = ref(false)
const showOnboarding = computed(() => onboardingEntry.value !== null || (accountsLoaded.value && !store.accounts.length))
/** A sign-in succeeded: keep the wizard while the account list goes 0 → 1. */
function keepOnboarding() {
  onboardingEntry.value ??= 'screen'
}
function closeOnboarding(reload: boolean) {
  onboardingEntry.value = null
  if (!reload || !store.accounts.length) return
  void store.fetchEvents(true)
  void store.fetchCalendars()
}

onMounted(async () => {
  await store.fetchAccounts()
  accountsLoaded.value = true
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

// Back online: reload at once instead of waiting for a focus or a click.
useEventListener(window, 'online', () => {
  if (store.accounts.length) void store.fetchEvents(true)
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
const editorDefaultTitle = ref('')
const editorDefaultCalendar = ref('')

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

/** `fromQuickCreate`: the title and calendar quick create had, kept in the editor. */
function openCreate(defaultStart?: Date, fromQuickCreate?: { title: string; calendar: string }) {
  editorMode.value = 'create'
  editorEvent.value = null
  editorDefaultStart.value = defaultStart ?? null
  editorDefaultTitle.value = fromQuickCreate?.title ?? ''
  editorDefaultCalendar.value = fromQuickCreate?.calendar ?? ''
  editorOpen.value = true
}

useCalendarKeys(action => {
  // A narrow window's event drawer is open: ←/→/N must not move the list or open a form behind it.
  if (showOnboarding.value || !store.accounts.length || detailOpen.value) return action === 'back' ? false : undefined
  if (action === 'back') return goBack()
  if (action === 'prev') store.step(-1)
  else if (action === 'next') store.step(1)
  else if (action === 'today') store.today()
  // A narrow window has no Week / Month (it always lists): the stored choice stays.
  else if ((action === 'week' || action === 'month') && store.displayMode === 'agenda') return
  else if (action === 'week') store.setViewMode('week')
  else if (action === 'month') store.setViewMode('month')
  else if (hasWritableCalendar.value && !editorOpen.value) openCreate()
})

// ── Quick create (double-click / Enter on an empty slot of a grid) ──
const quickCreate = ref<{ start: Date; anchor: HTMLElement } | null>(null)

/** Only when a writable calendar exists. */
function onGridQuickCreate(request: { start: Date; anchor: HTMLElement }) {
  if (!hasWritableCalendar.value) return
  quickCreate.value = request
}

function onQuickCreateMore(p: { start: Date; title: string; calendar: string }) {
  quickCreate.value = null
  openCreate(p.start, { title: p.title, calendar: p.calendar })
}

// The grid it is anchored to goes away when the window turns narrow (or the view changes).
watch(() => store.displayMode, () => { quickCreate.value = null })

function openEdit() {
  if (!selected.value) return
  editorMode.value = 'edit'
  editorEvent.value = selected.value
  editorDefaultStart.value = null
  editorDefaultTitle.value = ''
  editorDefaultCalendar.value = ''
  // The narrow drawer would sit under the editor; the docked panel stays and shows the saved copy.
  if (store.narrow) selected.value = null
  editorOpen.value = true
}

// The delete dialog (name, this event / all events, email the guests) answers through this.
const deleteAsk = ref<{ event: CalEvent; resolve: (choice: ScopeChoice | null) => void } | null>(null)

function answerDelete(choice: ScopeChoice | null) {
  deleteAsk.value?.resolve(choice)
  deleteAsk.value = null
}

async function confirmDelete() {
  const ev = selected.value
  if (!ev || deleteAsk.value) return
  const choice = await new Promise<ScopeChoice | null>(resolve => { deleteAsk.value = { event: ev, resolve } })
  if (!choice) return
  try {
    const accountEmail = store.accounts.find(a => a.id === ev.account_id)?.email ?? null
    await store.deleteEvent(ev.account_id, ev.calendar_id, ev.id, deleteOptions(scopeDialogModel(ev, accountEmail), choice))
    toast.success(t('calendar.view.deleteSuccess'))
    selected.value = null
  } catch (e) {
    // A coded error reads as a sentence; its raw detail goes to the second line.
    const msg = backendErrorText(e, t)
    toast.error(t('calendar.view.deleteFailed', { msg }), undefined, undefined, msg === String(e) ? undefined : String(e))
  }
}

// App/target language for auto-translate (from Settings → Translate).
const targetLang = computed(() => appSettings.settings?.translate_target_lang || 'vi')

// Re-translate when the event set changes (fetch / navigation) while on.
watch(
  () => [store.events, store.autoTranslate] as const,
  () => { if (store.autoTranslate) void store.translateVisible(targetLang.value) },
)

const emptyText = computed(() =>
  store.displayMode === 'agenda' ? t('calendarViews.agenda.empty')
    : store.displayMode === 'month' ? t('calendarSync.emptyMonth') : t('calendarSync.emptyWeek'),
)

const displayState = computed(() =>
  calendarDisplayState({
    hasData: store.answeredAt !== null,
    error: store.error !== null,
    stale: store.staleAt !== null,
    accountCount: store.accounts.length,
    accountErrorCount: store.errors.length,
    eventCount: store.visibleEvents.length,
  }),
)

// The empty state's "N hidden · show" opens the header's calendar picker.
const picker = ref<InstanceType<typeof CalendarPicker> | null>(null)

// Placeholder blocks per day column (top offset / height in %), varied so the
// wait reads as "events are coming" rather than a blank grid.
const SKELETON_BLOCKS = [
  [[8, 10], [40, 14]], [[20, 8]], [[12, 12], [55, 10]], [[30, 16]],
  [[6, 8], [36, 10], [62, 8]], [[18, 12]], [[44, 10]],
]

// ── Right panel: Today, or the picked event (a drawer in a narrow window) ──
const root = ref<HTMLElement | null>(null)
const selected = ref<CalEvent | null>(null)
/** Remembered per window (lib/calendarPanel); a narrow window has no panel. */
const panelOpen = ref(readPanelOpen(viewStorage()))
const shown = computed(() => panelView(!!selected.value, store.narrow, panelOpen.value))
/** The narrow window's drawer: modal, so the keys stay quiet behind it. */
const detailOpen = computed(() => shown.value === 'drawer')

function setPanelOpen(open: boolean) {
  panelOpen.value = open
  if (!writePanelOpen(viewStorage(), open)) console.warn('[calendar] panel state not saved; it resets in a new window')
}

/** `fromReminder`: a reminder click, whose panel offers "Snooze 5 min"; any other open drops that offer. */
function openEvent(ev: CalEvent, fromReminder = false) {
  if (!fromReminder) store.clearReminderOpened()
  selected.value = ev
  if (!store.narrow && !panelOpen.value) setPanelOpen(true)
}

function backToToday() {
  selected.value = null
}

/** Closing the panel drops the pick too: it never holds a hidden event. */
function togglePanel() {
  if (panelOpen.value) selected.value = null
  setPanelOpen(!panelOpen.value)
}

/** Esc: from the docked detail back to Today; false leaves the key alone. */
function goBack(): boolean {
  if (!escapeGoesBack({ hasSelection: !!selected.value, narrow: store.narrow, modalOpen: hasOpenModal() })) return false
  backToToday()
  return true
}

// "Today" and "Next" follow today, whatever period the grid shows.
const clock = useMinuteClock()
const { events: todayEvents } = useCalendarToday(clock)

// A reload (an answer sent, an edit saved, another week) brings fresh copies: show the new one,
// also for an event picked from Today while the grid shows another period.
watch([() => store.events, todayEvents], ([events, today]) => {
  selected.value = reselect(selected.value, [...events, ...today])
})
// Widened from a narrow window with its drawer open while the panel is closed.
watch(shown, (v) => { if (v === 'hidden') selected.value = null })
// The focused control can leave with the panel's content (a row of Today, "‹ Today", ›):
// focus then goes to the new content's heading, or to the header toggle once it closed.
watch(shown, async () => {
  await nextTick()
  const active = document.activeElement
  if (active && active !== document.body) return
  const target = root.value?.querySelector<HTMLElement>('aside [data-panel-heading]')
    ?? root.value?.querySelector<HTMLElement>('[data-panel-toggle]')
  target?.focus()
})

// The narrow ⋯ menu runs these hidden controls.
const reminders = ref<InstanceType<typeof CalendarReminderPopover> | null>(null)
const mergeBack = ref<InstanceType<typeof MergeBackButton> | null>(null)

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

// A reminder click asks us to open a specific event's detail (panel, or drawer when narrow). `immediate`
// covers the case where the click routed here and this view is mounting fresh.
watch(
  () => store.requestedEvent,
  (ev) => {
    if (!ev) return
    openEvent(ev, true)
    void store.fetchEvents() // refresh the grid for the event's period
    store.clearRequestedEvent()
  },
  { immediate: true },
)

// "From Puppeteer" (schedule runs, note due dates): week / month grid only, not the list.
const overlay = useCalendarOverlay(
  computed(() => store.shownCalendars),
  computed(() => store.rangeBounds),
  props.standalone,
)
</script>

<template>
  <div ref="root" class="flex flex-col h-full">
    <!-- Header: title · ‹ Today › · period (left); calendars · Week/Month · refresh · bell · panel · Create (right).
         Narrow: title · Today (left); calendars · refresh · ⋯ · + (right). -->
    <PageHeader :title="t('calendar.title')">
      <template #meta>
        <BetaBadge />
        <template v-if="store.accounts.length">
          <CalendarNavControls :compact="store.narrow" />
          <MonthPickerPopover v-if="!store.narrow" />
        </template>
      </template>
      <template #actions>
        <template v-if="store.accounts.length">
          <!-- The wizard's step 3 is the one place to choose calendars while it shows. -->
          <CalendarPicker v-if="!showOnboarding" ref="picker" :target-lang="targetLang" @add-account="onboardingEntry = 'add'" />
          <CalendarHeaderControls v-if="!showOnboarding" :can-create="hasWritableCalendar" @create="openCreate()">
            <CalendarReminderPopover ref="reminders">
              <template v-if="store.narrow" #trigger>
                <CalendarMoreMenu
                  :pinned="floating ? floating.pinned.value : null"
                  :can-merge="standalone"
                  @pin="floating?.togglePin()"
                  @merge="mergeBack?.merge()"
                  @reminders="reminders?.openPopover()"
                />
              </template>
            </CalendarReminderPopover>
            <Button
              v-if="!store.narrow"
              data-panel-toggle
              :variant="panelOpen ? 'primary' : 'outline'"
              size="icon"
              :aria-pressed="panelOpen"
              :aria-label="t('calendarPanel.toggle')"
              :title="t('calendarPanel.toggle')"
              @click="togglePanel"
            >
              <PanelRight class="h-3.5 w-3.5" aria-hidden="true" />
            </Button>
          </CalendarHeaderControls>
          <!-- Behind the wizard: no Create, Week / Month or panel; the bell (narrow: the ⋯ menu) stays. -->
          <CalendarReminderPopover v-else ref="reminders">
            <template v-if="store.narrow" #trigger>
              <CalendarMoreMenu
                :pinned="floating ? floating.pinned.value : null"
                :can-merge="standalone"
                @pin="floating?.togglePin()"
                @merge="mergeBack?.merge()"
                @reminders="reminders?.openPopover()"
              />
            </template>
          </CalendarReminderPopover>
        </template>

        <!-- Standalone window: pin on top (same control as the PR Inbox window) -->
        <Button
          v-if="floating && !store.narrow"
          :variant="floating.pinned.value ? 'primary' : 'outline'"
          size="icon"
          :aria-pressed="floating.pinned.value"
          :title="floating.pinned.value ? t('item.unpin') : t('item.pin')"
          :aria-label="floating.pinned.value ? t('item.unpin') : t('item.pin')"
          @click="floating.togglePin()"
        >
          <component :is="floating.pinned.value ? Pin : PinOff" class="h-3.5 w-3.5" />
        </Button>

        <MergeBackButton v-if="standalone" v-show="!store.narrow" ref="mergeBack" screen="calendar" :path="CALENDAR_PATH" />
        <DetachButton v-else :target="calendarTarget" />
      </template>
    </PageHeader>

    <CalendarLoadBanner />
    <CalendarErrorBanner :standalone="standalone" />

    <CalendarOnboarding
      v-if="showOnboarding"
      :standalone="standalone"
      :entry="onboardingEntry ?? 'screen'"
      @signed-in="keepOnboarding"
      @close="closeOnboarding"
    />

    <!-- Two columns: the grid, then the right panel (a narrow window lists, and opens events in a drawer) -->
    <div v-else-if="store.accounts.length" class="flex flex-1 min-h-0">
      <!-- First load of a range: placeholder columns instead of an empty grid -->
      <div
        v-if="displayState === 'loading-first'"
        class="flex-1 min-w-0 grid grid-cols-7 gap-px p-4"
        role="status"
        :aria-label="t('calendarSync.loading')"
      >
        <div v-for="(blocks, day) in SKELETON_BLOCKS" :key="day" class="relative">
          <Skeleton
            v-for="([top, height], i) in blocks"
            :key="i"
            class="absolute inset-x-1"
            :style="{ top: `${top}%`, height: `${height}%` }"
          />
        </div>
      </div>

      <!-- Grid -->
      <div v-else class="relative flex-1 min-w-0">
        <!-- Nothing in this range: a card over the grid, which stays clickable around it -->
        <div
          v-if="displayState === 'empty'"
          class="pointer-events-none absolute inset-0 z-10 flex items-center justify-center"
        >
          <div class="pointer-events-auto flex flex-col items-center gap-2 rounded-lg border border-border bg-card px-6 py-4 shadow-sm">
            <p class="text-sm font-medium">{{ emptyText }}</p>
            <p v-if="store.hiddenCalendarCount" class="text-xs text-muted-foreground">
              {{ t('calendarPicker.hiddenCalendars', { n: store.hiddenCalendarCount }, store.hiddenCalendarCount) }} ·
              <button
                type="button"
                class="cursor-pointer text-primary underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring rounded-sm"
                @click="picker?.openPicker()"
              >
                {{ t('calendarPicker.showHidden') }}
              </button>
            </p>
            <Button v-if="hasWritableCalendar" variant="primary" size="sm" @click="openCreate()">
              <Plus class="h-3.5 w-3.5" />
              {{ t('calendar.editor.create') }}
            </Button>
            <p v-if="hasWritableCalendar && store.displayMode !== 'agenda'" class="text-xs text-muted-foreground">
              {{ t('calendarViews.quickCreateHint') }}
            </p>
          </div>
        </div>
        <div v-if="store.displayMode === 'agenda'" class="flex h-full flex-col">
          <CalendarNextCard class="mx-3 mt-2 shrink-0" :events="todayEvents" show-calendar @select="openEvent" />
          <CalendarAgenda
            class="min-h-0 flex-1"
            :events="store.displayEvents"
            :bounds="store.rangeBounds"
            :color-for="store.colorFor"
            @select="openEvent"
          />
        </div>
        <CalendarWeekGrid
          v-else-if="store.displayMode === 'week'"
          :anchor-date="store.anchorDate"
          :events="store.displayEvents"
          :color-for="store.colorFor"
          :can-create="hasWritableCalendar"
          :overlay="overlay.items.value"
          :selected-key="selected ? eventKey(selected) : null"
          @select="openEvent"
          @quick-create="onGridQuickCreate"
          @open-overlay="overlay.open"
        />
        <CalendarMonthGrid
          v-else
          :anchor-date="store.anchorDate"
          :events="store.displayEvents"
          :color-for="store.colorFor"
          :show-lunar="store.lunarEnabled"
          :can-create="hasWritableCalendar"
          :overlay="overlay.items.value"
          :selected-key="selected ? eventKey(selected) : null"
          @select="openEvent"
          @more-click="onMoreClick"
          @quick-create="onGridQuickCreate"
          @open-week="d => store.goToDate(d, 'week')"
          @open-overlay="overlay.open"
        />
      </div>

      <aside
        v-if="shown === 'today' || shown === 'event'"
        class="flex w-[340px] shrink-0 flex-col min-h-0 border-l border-border bg-card"
        :aria-label="selected ? t('calendar.view.eventDetails') : t('calendar.view.reltoday')"
      >
        <EventPanel
          v-if="selected"
          :event="selected"
          :can-edit="canEditSelected"
          :target-lang="targetLang"
          docked
          @back="backToToday"
          @close="togglePanel"
          @edit="openEdit"
          @delete="confirmDelete"
        />
        <TodayPanel v-else :events="todayEvents" :color-for="store.colorFor" @select="openEvent" @close="togglePanel" />
      </aside>
    </div>

    <!-- A narrow window: the picked event slides in from the right -->
    <Drawer :open="detailOpen" size="sm" :aria-label="t('calendar.view.eventDetails')" @close="backToToday">
      <EventPanel
        v-if="selected"
        :event="selected"
        :can-edit="canEditSelected"
        :target-lang="targetLang"
        :docked="false"
        @edit="openEdit"
        @delete="confirmDelete"
      />
    </Drawer>
    <EventScopeDialog mode="delete" :open="!!deleteAsk" :event="deleteAsk?.event ?? null" @confirm="answerDelete" @cancel="answerDelete(null)" />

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
      :default-title="editorDefaultTitle"
      :default-calendar="editorDefaultCalendar"
      @close="editorOpen = false"
    />

    <!-- Quick create, anchored at the slot that asked for it -->
    <QuickCreatePopover :request="quickCreate" @close="quickCreate = null" @more-details="onQuickCreateMore" />
  </div>
</template>
