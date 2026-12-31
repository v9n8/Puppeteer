<script setup lang="ts">
// Calendar display options (lunar, accounts, auto-translate, reminders). Every
// row drives the store directly; the view owns the translate target language.
import { computed, ref, toRef } from 'vue'
import { useI18n } from 'vue-i18n'
import { intlLocale } from '@/lib/dateValue'
import { onClickOutside } from '@vueuse/core'
import { Settings2, Check, Languages, Bell, Moon } from 'lucide-vue-next'
import { Button, DropdownLabel, AppSelect, Spinner, ToggleSwitch } from '@/components/ui'
import { useGoogleCalendarStore } from '@/stores/googleCalendar'

const props = defineProps<{ targetLang: string }>()
const targetLang = toRef(props, 'targetLang')

const store = useGoogleCalendarStore()
const { t, locale } = useI18n()

const jsLocale = computed(() => intlLocale(locale.value))

const settingsOpen = ref(false)
const settingsWrap = ref<HTMLElement | null>(null)
onClickOutside(settingsWrap, () => { settingsOpen.value = false })

// Its name in the UI language ("Vietnamese" / "Tiếng Việt"); a code Intl refuses is shown as is.
const targetLangName = computed(() => {
  try {
    return new Intl.DisplayNames([jsLocale.value], { type: 'language' }).of(targetLang.value) ?? targetLang.value
  } catch {
    return targetLang.value
  }
})

function toggleAutoTranslate() {
  store.setAutoTranslate(!store.autoTranslate, targetLang.value)
}

const LEAD_OPTIONS = computed(() => [
  { value: '5', label: t('calendar.view.leadMin', { n: 5 }) },
  { value: '10', label: t('calendar.view.leadMin', { n: 10 }) },
  { value: '15', label: t('calendar.view.leadMin', { n: 15 }) },
  { value: '30', label: t('calendar.view.leadMin', { n: 30 }) },
  { value: '60', label: t('calendar.view.leadHour') },
])
</script>

<template>
  <div ref="settingsWrap" class="relative">
    <Button
      variant="outline"
      size="icon"
      :aria-label="t('calendar.view.displayOptions')"
      :title="t('calendar.view.displayOptions')"
      :class="settingsOpen ? 'bg-accent text-foreground' : ''"
      @click="settingsOpen = !settingsOpen"
    >
      <Settings2 class="h-3.5 w-3.5" />
    </Button>

    <div
      v-if="settingsOpen"
      class="absolute right-0 top-full z-50 mt-2 w-64 rounded-lg border border-popover-border bg-popover p-3 shadow-xl shadow-black/30"
    >
      <!-- Lunar calendar -->
      <div class="mb-3">
        <button
          type="button"
          role="switch"
          :aria-checked="store.lunarEnabled"
          class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="store.setLunarEnabled(!store.lunarEnabled)"
        >
          <Moon class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1">
            <span class="block text-sm text-foreground">{{ t('calendar.view.lunarCalendar') }}</span>
          </span>
          <ToggleSwitch indicator :checked="store.lunarEnabled" />
        </button>
      </div>

      <!-- Account show/hide -->
      <div>
        <DropdownLabel class="mb-1.5">{{ t('calendar.view.accounts') }}</DropdownLabel>
        <div class="flex flex-col gap-0.5 max-h-52 overflow-auto">
          <button
            v-for="a in store.accounts"
            :key="a.id"
            type="button"
            class="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm cursor-pointer hover:bg-accent transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            :class="store.visibleAccountIds.has(a.id) ? 'text-foreground' : 'text-muted-foreground'"
            :title="a.email || a.label"
            :aria-pressed="store.visibleAccountIds.has(a.id)"
            @click="store.toggleAccount(a.id)"
          >
            <span
              class="h-2.5 w-2.5 shrink-0 rounded-full transition-opacity"
              :style="{
                backgroundColor: store.colorFor(a.id),
                opacity: store.visibleAccountIds.has(a.id) ? 1 : 0.3,
              }"
            />
            <span class="min-w-0 flex-1 truncate">{{ a.label }}</span>
            <Check
              v-if="store.visibleAccountIds.has(a.id)"
              class="h-4 w-4 shrink-0 text-primary"
            />
          </button>
        </div>
      </div>

      <!-- Auto-translate -->
      <div class="mt-3 pt-3 border-t border-border/60">
        <button
          type="button"
          role="switch"
          :aria-checked="store.autoTranslate"
          :title="t('calendar.view.autoTranslateHint', { lang: targetLangName })"
          class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="toggleAutoTranslate"
        >
          <Languages class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1">
            <span class="block text-sm text-foreground">{{ t('calendar.view.autoTranslate') }}</span>
          </span>
          <Spinner v-if="store.translating" class="shrink-0" tone="muted" size="sm" />
          <ToggleSwitch indicator :checked="store.autoTranslate" />
        </button>
      </div>

      <!-- Reminders -->
      <div class="mt-3 pt-3 border-t border-border/60">
        <button
          type="button"
          role="switch"
          :aria-checked="store.reminderEnabled"
          class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="store.setReminderEnabled(!store.reminderEnabled)"
        >
          <Bell class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1">
            <span class="block text-sm text-foreground">{{ t('calendar.view.eventReminders') }}</span>
          </span>
          <ToggleSwitch indicator :checked="store.reminderEnabled" />
        </button>
        <div v-if="store.reminderEnabled" class="mt-2 flex items-center gap-2 px-1">
          <span class="text-2xs text-muted-foreground">{{ t('calendar.view.remindBefore') }}</span>
          <AppSelect
            :model-value="String(store.reminderLeadMin)"
            :options="LEAD_OPTIONS"
            size="sm"
            class="w-28"
            :aria-label="t('calendar.view.remindBefore')"
            @update:model-value="v => store.setReminderLeadMin(Number(v))"
          />
        </div>
      </div>
    </div>
  </div>
</template>
