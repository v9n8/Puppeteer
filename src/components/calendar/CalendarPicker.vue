<script setup lang="ts">
// "Calendars (N) ▾" button + popover of the Calendar header: which calendars the
// grid shows, per account (one tick for the whole account, the dash when only some
// are on). The choice is the app setting `calendar.shown_calendars`, shared by every
// window (store `setShownCalendars`; rules in lib/calendarPicker.ts). Below the
// accounts sits the "hide events I declined" tick (lib/calendarRsvp.ts). The lunar and
// auto-translate switches sit at the end, behind the same ▾, as the header keeps no
// options button for them. Built like NotesOptionsPopover: Esc / outside click
// close it, focus goes back to the button. The view opens it from the empty state.
import { computed, ref, toRef, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { ChevronDown, Languages, Moon } from 'lucide-vue-next'
import { Button, Checkbox, Spinner, ToggleSwitch } from '@/components/ui'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { intlLocale } from '@/lib/dateValue'
import {
  accountState, isCalendarShown, isReadOnlyCalendar, shownCount, withAccount, withCalendar,
} from '@/lib/calendarPicker'
import { overlayFlags, overlayGroupState, toggleOverlayIds } from '@/lib/calendarOverlay'
import { useGoogleCalendarStore, type CalendarMeta } from '@/stores/googleCalendar'

const props = defineProps<{ targetLang: string }>()
const targetLang = toRef(props, 'targetLang')

const store = useGoogleCalendarStore()
const { t, locale } = useI18n()
const { toastError } = useFeatureErrorToast()

// Ties each row's <label> to its box, so the label text toggles it too; the box
// carries the name and tooltip, the text is hidden from screen readers so it is read once.
const uid = useId()
const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => { open.value = false })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

function openPicker() {
  open.value = true
}
defineExpose({ openPicker })

/** "+ Add Google account": the view opens the first-run wizard at sign-in. */
const emit = defineEmits<{ addAccount: [] }>()
function addAccount() {
  open.value = false
  emit('addAccount')
}

const count = computed(() => shownCount(store.calendars, store.shownCalendars))

// Accounts in the header's order; one whose calendar list failed has no rows (the banner tells why).
const groups = computed(() =>
  store.accounts
    .map(account => ({
      account,
      calendars: store.calendars.filter(c => c.account_id === account.id),
      state: accountState(store.calendars, store.shownCalendars, account.id),
    }))
    .filter(g => g.calendars.length > 0),
)

/** Accounts with at least one shown calendar: their colour dots on the button. */
const dotAccounts = computed(() => groups.value.filter(g => g.state !== 'none').map(g => g.account))

async function save(next: string[]) {
  try {
    await store.setShownCalendars(next)
  } catch (e) {
    toastError(e, { summary: t('errors.settings.saveFailed') })
  }
}

function setCalendar(cal: CalendarMeta, on: boolean) {
  void save(withCalendar(store.calendars, store.shownCalendars, cal, on))
}

function setAccount(accountId: string, on: boolean) {
  void save(withAccount(store.calendars, store.shownCalendars, accountId, on))
}

async function setHideDeclined(on: boolean) {
  try {
    await store.setHideDeclined(on)
  } catch (e) {
    toastError(e, { summary: t('errors.settings.saveFailed') })
  }
}

// "From Puppeteer": schedule runs and note due dates drawn on the grid, off until ticked.
const overlay = computed(() => overlayFlags(store.shownCalendars))
const overlayState = computed(() => overlayGroupState(store.shownCalendars))

function setOverlay(part: 'schedules' | 'notes' | 'group', on: boolean) {
  void save(toggleOverlayIds(store.shownCalendars, part, on))
}

// Its name in the UI language ("Vietnamese" / "Tiếng Việt"); a code Intl refuses is shown as is.
const jsLocale = computed(() => intlLocale(locale.value))
const targetLangName = computed(() => {
  try {
    return new Intl.DisplayNames([jsLocale.value], { type: 'language' }).of(targetLang.value) ?? targetLang.value
  } catch {
    return targetLang.value
  }
})
</script>

<template>
  <div ref="wrap" class="relative shrink-0">
    <Button
      variant="outline"
      size="sm"
      :class="open ? 'bg-accent text-foreground' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :title="t('calendarPicker.title')"
      @click="open = !open"
    >
      <span v-if="dotAccounts.length" class="flex gap-0.5" aria-hidden="true">
        <span
          v-for="a in dotAccounts"
          :key="a.id"
          class="h-2 w-2 rounded-full"
          :style="{ backgroundColor: store.colorFor(a.id) }"
        />
      </span>
      {{ store.calendars.length ? t('calendarPicker.buttonCount', { n: count }) : t('calendarPicker.button') }}
      <ChevronDown class="h-3.5 w-3.5" aria-hidden="true" />
    </Button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('calendarPicker.title')"
      class="absolute right-0 top-full z-50 mt-2 max-h-[70vh] w-72 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border border-popover-border bg-popover p-3 shadow-xl shadow-black/30"
    >
      <div v-for="(g, gi) in groups" :key="g.account.id" class="mt-2 flex flex-col gap-0.5 first:mt-0">
        <label :for="`${uid}-${gi}`" class="flex cursor-pointer items-center gap-2 rounded-md px-1 py-1">
          <Checkbox
            :id="`${uid}-${gi}`"
            :label="g.account.email || g.account.label"
            :model-value="g.state === 'all'"
            :indeterminate="g.state === 'some'"
            @update:model-value="on => setAccount(g.account.id, on)"
          />
          <span class="h-2.5 w-2.5 shrink-0 rounded-full" aria-hidden="true" :style="{ backgroundColor: store.colorFor(g.account.id) }" />
          <span class="min-w-0 flex-1 truncate text-sm font-semibold text-foreground" aria-hidden="true" :title="g.account.email || g.account.label">
            {{ g.account.email || g.account.label }}
          </span>
        </label>
        <label
          v-for="(c, ci) in g.calendars"
          :key="c.calendar_id"
          :for="`${uid}-${gi}-${ci}`"
          class="flex cursor-pointer items-center gap-2 rounded-md py-1 pl-6 pr-1"
        >
          <Checkbox
            :id="`${uid}-${gi}-${ci}`"
            :label="c.summary"
            :model-value="isCalendarShown(c, store.shownCalendars)"
            @update:model-value="on => setCalendar(c, on)"
          />
          <span class="min-w-0 flex-1 truncate text-sm text-foreground" aria-hidden="true" :title="c.summary">{{ c.summary }}</span>
          <span v-if="isReadOnlyCalendar(c)" class="shrink-0 text-2xs text-muted-foreground">{{ t('calendarPicker.readOnly') }}</span>
        </label>
      </div>

      <div class="mt-2 flex flex-col gap-0.5">
        <label :for="`${uid}-app`" class="flex cursor-pointer items-center gap-2 rounded-md px-1 py-1">
          <Checkbox
            :id="`${uid}-app`"
            :label="t('calendarOverlay.group')"
            :model-value="overlayState === 'all'"
            :indeterminate="overlayState === 'some'"
            @update:model-value="on => setOverlay('group', on)"
          />
          <!-- The layer's look on the grid, where the account rows show their colour -->
          <span class="h-2.5 w-2.5 shrink-0 rounded-sm border border-dashed border-warning bg-warning/10" aria-hidden="true" />
          <span class="min-w-0 flex-1 truncate text-sm font-semibold text-foreground" aria-hidden="true">{{ t('calendarOverlay.group') }}</span>
        </label>
        <label :for="`${uid}-app-schedules`" class="flex cursor-pointer items-center gap-2 rounded-md py-1 pl-6 pr-1">
          <Checkbox
            :id="`${uid}-app-schedules`"
            :label="t('calendarOverlay.schedules')"
            :model-value="overlay.schedules"
            @update:model-value="on => setOverlay('schedules', on)"
          />
          <span class="min-w-0 flex-1 truncate text-sm text-foreground" aria-hidden="true">{{ t('calendarOverlay.schedules') }}</span>
        </label>
        <label :for="`${uid}-app-notes`" class="flex cursor-pointer items-center gap-2 rounded-md py-1 pl-6 pr-1">
          <Checkbox
            :id="`${uid}-app-notes`"
            :label="t('calendarOverlay.notes')"
            :model-value="overlay.notes"
            @update:model-value="on => setOverlay('notes', on)"
          />
          <span class="min-w-0 flex-1 truncate text-sm text-foreground" aria-hidden="true">{{ t('calendarOverlay.notes') }}</span>
        </label>
      </div>

      <div class="mt-3 border-t border-border/60 pt-3">
        <label :for="`${uid}-declined`" class="flex cursor-pointer items-center gap-2 rounded-md px-1 py-1">
          <Checkbox
            :id="`${uid}-declined`"
            :label="t('calendarRsvp.hideDeclined')"
            :model-value="store.hideDeclined"
            @update:model-value="setHideDeclined"
          />
          <span class="min-w-0 flex-1 text-sm text-foreground" aria-hidden="true">{{ t('calendarRsvp.hideDeclined') }}</span>
        </label>
      </div>

      <!-- Lunar calendar -->
      <div class="mt-3 border-t border-border/60 pt-3">
        <button
          type="button"
          role="switch"
          :aria-checked="store.lunarEnabled"
          class="flex w-full cursor-pointer items-center gap-2 rounded-md px-1 py-1 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="store.setLunarEnabled(!store.lunarEnabled)"
        >
          <Moon class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1 text-sm text-foreground">{{ t('calendar.view.lunarCalendar') }}</span>
          <ToggleSwitch indicator :checked="store.lunarEnabled" />
        </button>

        <!-- Auto-translate -->
        <button
          type="button"
          role="switch"
          :aria-checked="store.autoTranslate"
          :title="t('calendar.view.autoTranslateHint', { lang: targetLangName })"
          class="mt-1 flex w-full cursor-pointer items-center gap-2 rounded-md px-1 py-1 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="store.setAutoTranslate(!store.autoTranslate, targetLang)"
        >
          <Languages class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1 text-sm text-foreground">{{ t('calendar.view.autoTranslate') }}</span>
          <Spinner v-if="store.translating" class="shrink-0" tone="muted" size="sm" />
          <ToggleSwitch indicator :checked="store.autoTranslate" />
        </button>
      </div>

      <!-- Last row, as drawn: an outline button with no divider of its own (the shared Button has no dashed look). -->
      <Button variant="outline" size="sm" class="mt-2 w-full" @click="addAccount">
        {{ t('calendarOnboarding.addAccount') }}
      </Button>
    </div>
  </div>
</template>
