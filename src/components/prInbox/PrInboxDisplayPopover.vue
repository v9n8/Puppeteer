<script setup lang="ts">
// "Display" toolbar button + popover for the PR inbox: group-by, density,
// the background check period, auto-set Done, the re-review and reading-guide prompts,
// hide-bots and the bot-accounts dialog. Mirrors CalendarView's display-options
// popover — same trigger state, panel, uppercase section labels, segmented
// control and full-row `role="switch"` toggle — so view settings look the same
// on every screen. Group-by and the check period are radio lists rather than
// AppSelects: the select's teleported menu sits outside the panel, so picking
// an option would count as an outside click and close the popover.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { usePrInboxStore, type PrInboxDensity } from '@/stores/prInbox'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { PR_GROUP_BY_OPTIONS } from '@/lib/prInboxGrouping'
import { POLL_MINUTES_SETTING, POLL_MINUTE_OPTIONS, parsePollMinutes, type PollMinutes } from '@/lib/prInboxPoll'
import {
  REREVIEW_PROMPT_MODE_SETTING, REREVIEW_PROMPT_MODES, parseRereviewMode, type RereviewPromptMode,
} from '@/lib/prInboxRereview'
import { AUTO_DONE_SETTING, parseAutoDone } from '@/lib/autoDone'
import { Button, DropdownLabel, SegmentedControl } from '@/components/ui'
import { Check, CircleCheck, Eye, EyeOff, KeyRound, SlidersHorizontal, ChevronRight, Pencil } from 'lucide-vue-next'

const emit = defineEmits<{ 'manage-bots': []; 'edit-rereview-prompt': []; 'edit-guide-prompt': [] }>()

const { t } = useI18n()
const store = usePrInboxStore()
const appSettings = useAppSettingsStore()
const { toast } = useToast()

const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const radiogroup = ref<HTMLElement | null>(null)
const pollGroup = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => { open.value = false })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

// Radio groups: roving tabindex (only the checked radio is tabbable); arrow
// keys move the selection and focus, wrapping around, like native radios.
function onRadioKey<T>(
  e: KeyboardEvent,
  options: readonly T[],
  current: T,
  select: (value: T) => unknown,
  group: HTMLElement | null,
) {
  const step = e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1
    : e.key === 'ArrowUp' || e.key === 'ArrowLeft' ? -1
      : 0
  const n = options.length
  let next: number
  if (step !== 0) next = (options.indexOf(current) + step + n) % n
  else if (e.key === 'Home') next = 0
  else if (e.key === 'End') next = n - 1
  else return
  e.preventDefault()
  select(options[next])
  group?.querySelectorAll<HTMLElement>('[role="radio"]')[next]?.focus()
}

// "Check automatically": the backend poller's period, an app setting shared by
// every window (the poller wakes up on a change).
watch(open, (isOpen) => { if (isOpen) void appSettings.ensureLoaded().catch(() => {}) })
const pollMinutes = computed(() => parsePollMinutes(appSettings.settings?.[POLL_MINUTES_SETTING]))
const pollLabel = (m: PollMinutes) => (m === 0 ? t('prInbox.poll.off') : t('prInbox.poll.minutes', { n: m }))

// An app setting shared by every window: shown at once, reloaded if the write fails.
async function saveSetting(
  key: typeof POLL_MINUTES_SETTING | typeof REREVIEW_PROMPT_MODE_SETTING | typeof AUTO_DONE_SETTING,
  value: string,
) {
  if (appSettings.settings) appSettings.settings[key] = value
  try {
    await invoke('update_setting', { key, value })
    void appSettings.notifyChanged([key])
  } catch (e) {
    await appSettings.refresh().catch(() => {})
    toast.error(errorText(e, t))
  }
}

async function setPollMinutes(m: PollMinutes) {
  if (m === pollMinutes.value) return
  await saveSetting(POLL_MINUTES_SETTING, String(m))
}

// Auto-set Done when the PR is merged (off by default): the backend does it
// after each background check, so it also needs a check period.
const autoDone = computed(() => parseAutoDone(appSettings.settings?.[AUTO_DONE_SETTING]))

async function toggleAutoDone() {
  await saveSetting(AUTO_DONE_SETTING, autoDone.value ? 'false' : 'true')
}

// Re-review prompt: the default one, or the user's own (edited in a dialog —
// the popover is too narrow for a multi-line prompt, and closes on outside click).
const rereviewMode = computed(() => parseRereviewMode(appSettings.settings?.[REREVIEW_PROMPT_MODE_SETTING]))
const rereviewModeOptions = computed(() =>
  REREVIEW_PROMPT_MODES.map(m => ({ value: m, label: t(`prInbox.rereviewPrompt.${m}`) })),
)

async function setRereviewMode(m: RereviewPromptMode) {
  if (m === rereviewMode.value) return
  await saveSetting(REREVIEW_PROMPT_MODE_SETTING, m)
}

function editRereviewPrompt() {
  open.value = false
  emit('edit-rereview-prompt')
}

function editGuidePrompt() {
  open.value = false
  emit('edit-guide-prompt')
}

const DENSITIES: readonly PrInboxDensity[] = ['comfortable', 'compact']
const densityOptions = computed(() => DENSITIES.map(d => ({ value: d, label: t(`prInbox.density.${d}`) })))

function manageBots() {
  open.value = false
  emit('manage-bots')
}
</script>

<template>
  <div ref="wrap" class="relative shrink-0">
    <Button
      variant="outline"
      :class="open ? 'bg-accent text-foreground' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :title="t('prInbox.display.button')"
      :aria-label="t('prInbox.display.button')"
      @click="open = !open"
    >
      <SlidersHorizontal class="h-3.5 w-3.5" />
      <span class="hidden @[30rem]/toolbar:inline">{{ t('prInbox.display.button') }}</span>
    </Button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('prInbox.display.button')"
      class="absolute right-0 top-full z-50 mt-2 max-h-[70vh] w-64 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border border-border/60 bg-popover p-3 shadow-xl shadow-black/30"
    >
      <!-- Group by -->
      <div class="mb-3">
        <DropdownLabel class="mb-1.5">{{ t('prInbox.groupByLabel') }}</DropdownLabel>
        <div ref="radiogroup" role="radiogroup" :aria-label="t('prInbox.groupByLabel')">
          <button
            v-for="g in PR_GROUP_BY_OPTIONS"
            :key="g"
            type="button"
            role="radio"
            :aria-checked="store.groupBy === g"
            :tabindex="store.groupBy === g ? 0 : -1"
            class="flex w-full items-center gap-2 rounded-md px-1.5 py-1 text-left text-xs cursor-pointer transition-colors hover:bg-accent/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            :class="store.groupBy === g ? 'text-foreground font-medium' : 'text-muted-foreground'"
            @click="store.setGroupBy(g)"
            @keydown="onRadioKey($event, PR_GROUP_BY_OPTIONS, g, store.setGroupBy, radiogroup)"
          >
            <span class="min-w-0 flex-1 truncate">{{ t(`prInbox.groupBy.${g}`) }}</span>
            <Check v-if="store.groupBy === g" class="h-4 w-4 shrink-0 text-primary" />
          </button>
        </div>
      </div>

      <!-- Check automatically (background poll period) -->
      <div class="mb-3">
        <DropdownLabel class="mb-1.5">{{ t('prInbox.poll.label') }}</DropdownLabel>
        <div ref="pollGroup" role="radiogroup" :aria-label="t('prInbox.poll.label')">
          <button
            v-for="m in POLL_MINUTE_OPTIONS"
            :key="m"
            type="button"
            role="radio"
            :aria-checked="pollMinutes === m"
            :tabindex="pollMinutes === m ? 0 : -1"
            class="flex w-full items-center gap-2 rounded-md px-1.5 py-1 text-left text-xs cursor-pointer transition-colors hover:bg-accent/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            :class="pollMinutes === m ? 'text-foreground font-medium' : 'text-muted-foreground'"
            @click="setPollMinutes(m)"
            @keydown="onRadioKey($event, POLL_MINUTE_OPTIONS, m, setPollMinutes, pollGroup)"
          >
            <span class="min-w-0 flex-1 truncate">{{ pollLabel(m) }}</span>
            <Check v-if="pollMinutes === m" class="h-4 w-4 shrink-0 text-primary" />
          </button>
        </div>
      </div>

      <!-- Auto-set Done (GitHub only, with the background check) -->
      <div class="mb-3">
        <button
          type="button"
          role="switch"
          :aria-checked="autoDone"
          class="flex w-full items-start gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="toggleAutoDone"
        >
          <CircleCheck class="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1">
            <span class="block text-sm text-foreground">{{ t('prInbox.autoDone.label') }}</span>
            <span class="block text-2xs text-muted-foreground">{{ t('prInbox.autoDone.hint') }}</span>
          </span>
          <span
            class="relative mt-0.5 inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors"
            :class="autoDone ? 'bg-primary' : 'bg-muted'"
          >
            <span
              class="inline-block h-4 w-4 rounded-full bg-white shadow transition-transform"
              :class="autoDone ? 'translate-x-4' : 'translate-x-0.5'"
            />
          </span>
        </button>
      </div>

      <!-- Density -->
      <div class="mb-3">
        <DropdownLabel class="mb-1.5">{{ t('prInbox.density.label') }}</DropdownLabel>
        <SegmentedControl
          :model-value="store.density"
          :options="densityOptions"
          :aria-label="t('prInbox.density.label')"
          @update:model-value="store.setDensity"
        />
      </div>

      <!-- Re-review prompt -->
      <div class="mb-3">
        <DropdownLabel class="mb-1.5">{{ t('prInbox.rereviewPrompt.title') }}</DropdownLabel>
        <SegmentedControl
          :model-value="rereviewMode"
          :options="rereviewModeOptions"
          :aria-label="t('prInbox.rereviewPrompt.title')"
          @update:model-value="setRereviewMode"
        />
        <button
          v-if="rereviewMode === 'custom'"
          type="button"
          class="mt-1 flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer hover:bg-accent/60 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="editRereviewPrompt"
        >
          <Pencil class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1 text-sm text-foreground truncate">{{ t('prInbox.rereviewPrompt.edit') }}</span>
          <ChevronRight class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        </button>
      </div>

      <!-- Reading-guide prompt (blank = the default) -->
      <div class="mb-3">
        <DropdownLabel class="mb-1.5">{{ t('prInbox.guidePrompt.title') }}</DropdownLabel>
        <button
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer hover:bg-accent/60 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="editGuidePrompt"
        >
          <Pencil class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1 text-sm text-foreground truncate">{{ t('prInbox.guidePrompt.edit') }}</span>
          <ChevronRight class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        </button>
      </div>

      <!-- Bots -->
      <div class="pt-3 border-t border-border/60">
        <button
          type="button"
          role="switch"
          :aria-checked="store.hideBots"
          class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="store.setHideBots(!store.hideBots)"
        >
          <EyeOff class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1">
            <span class="block text-sm text-foreground">{{ t('prInbox.hideBots') }}</span>
          </span>
          <span
            class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors"
            :class="store.hideBots ? 'bg-primary' : 'bg-muted'"
          >
            <span
              class="inline-block h-4 w-4 rounded-full bg-white shadow transition-transform"
              :class="store.hideBots ? 'translate-x-4' : 'translate-x-0.5'"
            />
          </span>
        </button>
        <button
          type="button"
          class="mt-1 flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer hover:bg-accent/60 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="manageBots"
        >
          <KeyRound class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1 text-sm text-foreground truncate">{{ t('prInbox.botAccounts.button') }}</span>
          <span v-if="store.botLogins.length > 0" class="text-2xs text-muted-foreground tabular-nums">{{ store.botLogins.length }}</span>
          <ChevronRight class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        </button>
      </div>

      <!-- PRs already reviewed with another own account (hidden by default) -->
      <div class="pt-3 border-t border-border/60">
        <button
          type="button"
          role="switch"
          :aria-checked="store.showReviewedElsewhere"
          class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click="store.setShowReviewedElsewhere(!store.showReviewedElsewhere)"
        >
          <Eye class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1 text-sm text-foreground">{{ t('prInbox.reviewedElsewhere.toggle') }}</span>
          <span
            class="relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors"
            :class="store.showReviewedElsewhere ? 'bg-primary' : 'bg-muted'"
          >
            <span
              class="inline-block h-4 w-4 rounded-full bg-white shadow transition-transform"
              :class="store.showReviewedElsewhere ? 'translate-x-4' : 'translate-x-0.5'"
            />
          </span>
        </button>
      </div>
    </div>
  </div>
</template>
