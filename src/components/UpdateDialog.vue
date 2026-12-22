<script setup lang="ts">
// The update dialog (main window, `app.auto_update`): the one popup for a new
// release. It follows the backend's update state (composables/useUpdateCheck):
// the offer (Update now / Remind me later / Skip this version) with the notes of
// that release, then the download and install, then "Downloaded" (Windows) or
// "Installed" (macOS, Linux) with the way to reopen, or the error with Retry.
// Opens by itself for a new offer and when an update completes (lib/updatePopup);
// Esc and the close control are "Remind me later" / "Later" and are remembered
// for this run only (kept in useUpdateCheck, so a remount does not forget them).
// Checks once each time the app opens. Unmounted while the prop is off, and the
// backend refuses to check then too; never mounted in a remote-desktop window.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import { ExternalLink } from 'lucide-vue-next'
import { Badge, Button, Modal, Spinner } from '@/components/ui'
import { useUpdateCheck } from '@/composables/useUpdateCheck'
import { hasOpenModal } from '@/lib/modalStack'
import { notesView, releaseUrl, sortedNotes } from '@/lib/updateNotes'
import {
  dialogButtons,
  dialogMode,
  nextFocusIndex,
  remindKey,
  shouldAutoOpen,
  stateVersion,
  type DialogButton,
} from '@/lib/updatePopup'
import { downloadPercent, phaseText } from '@/lib/updateStatus'
import { visibleInterval } from '@/lib/visibleInterval'
import { KIND_TONE, noteText } from '@/lib/whatsNew'

const { t, locale } = useI18n()
const { state, working, reminded, remind, init, check, start, installStaged, restart, retry, skip } = useUpdateCheck()

const open = ref(false)

const mode = computed(() => dialogMode(state.value))
const visible = computed(() => open.value && mode.value !== null)
const version = computed(() => stateVersion(state.value))
const buttons = computed(() => (mode.value ? dialogButtons(mode.value, working.value) : []))

const offer = computed(() => {
  const s = state.value
  return s.phase === 'available' ? s : null
})
const notes = computed(() => {
  const n = notesView(offer.value?.notes)
  return n ? sortedNotes(n) : []
})
const releaseLink = computed(() => (offer.value ? releaseUrl(offer.value.version) : null))
const percent = computed(() => {
  const s = state.value
  return s.phase === 'downloading' ? downloadPercent(s.received, s.total) : null
})
const title = computed(() => {
  if (offer.value) return t('update.dialog.offerTitle', { version: offer.value.version })
  if (mode.value === 'error') return t('update.dialog.errorTitle')
  // The percent is shown on the progress bar, so the title stays still while it rises.
  if (state.value.phase === 'downloading') return t('update.phase.downloading', { version: state.value.version })
  return phaseText(state.value, t) ?? ''
})
// The line under the title: what the next step does, never more than the state proves.
const hint = computed(() => {
  if (offer.value) return t('update.dialog.current', { version: offer.value.current_version })
  if (mode.value === 'downloaded') return t('update.dialog.downloadedHint')
  if (mode.value === 'installed') return t('update.dialog.installedHint')
  return null
})
const errorText = computed(() => (mode.value === 'error' ? phaseText(state.value, t) : null))
const spinning = computed(() => mode.value === 'installing' || (mode.value === 'downloading' && percent.value === null))

function label(b: DialogButton): string {
  switch (b.id) {
    case 'update':
      return b.busy ? t('update.installing') : t('update.updateNow')
    case 'remind':
      return t('update.remindLater')
    case 'skip':
      return t('update.skip')
    case 'install_reopen':
      return t('update.installReopen')
    case 'restart':
      return t('update.restartNow')
    case 'later':
      return t('update.later')
    case 'retry':
      return t('common.retry')
  }
}

function close() {
  const key = remindKey(state.value)
  if (key) remind(key)
  open.value = false
}

function onButton(id: DialogButton['id']) {
  const s = state.value
  switch (id) {
    case 'update':
      if (s.phase === 'available') void start(s.version)
      break
    case 'skip': {
      const v = version.value
      close()
      if (v) void skip(v)
      break
    }
    case 'install_reopen':
      void installStaged()
      break
    case 'restart':
      void restart()
      break
    case 'retry':
      void retry()
      break
    default:
      close()
  }
}

function openRelease() {
  if (releaseLink.value) void openUrl(releaseLink.value).catch(() => {})
}

function tryOpen() {
  if (shouldAutoOpen({ state: state.value, reminded, dialogOpen: open.value, modalOpen: hasOpenModal() })) open.value = true
}

// A closed state (idle, up to date) takes the dialog down with it.
watch(mode, (m) => {
  if (m === null) open.value = false
})
watch(state, tryOpen)

// Modal has no focus trap: Tab and Shift+Tab cycle inside the dialog, and the
// primary button of each mode takes the focus first.
const bodyEl = ref<HTMLElement | null>(null)
const FOCUSABLE = 'button:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])'
const dialogEl = () => bodyEl.value?.closest<HTMLElement>('[role="dialog"]') ?? null

function focusPrimary() {
  dialogEl()?.querySelector<HTMLElement>('[data-update-primary]:not(:disabled)')?.focus()
}

// Again when a command ends (a cancelled quit question leaves the same button to press).
watch([visible, mode, working], async ([v]) => {
  if (!v) return
  await nextTick()
  focusPrimary()
})

function onTab(e: KeyboardEvent) {
  if (e.key !== 'Tab' || e.ctrlKey || e.altKey || e.metaKey) return
  const dialog = dialogEl()
  const target = e.target as Node | null
  // Another dialog on top (the quit question) keeps its own Tab.
  if (!dialog || (target && target !== document.body && !dialog.contains(target))) return
  const items = [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)]
  if (items.length === 0) return
  e.preventDefault()
  items[nextFocusIndex(items.indexOf(document.activeElement as HTMLElement), items.length, e.shiftKey)].focus()
}

watch(visible, (v) => {
  if (v) window.addEventListener('keydown', onTab)
  else window.removeEventListener('keydown', onTab)
})

// An offer or finish popup behind another dialog waits and is looked at again each second.
let stopRetry: (() => void) | null = null
onMounted(() => {
  stopRetry = visibleInterval(tryOpen, 1000)
  void init().then(check)
})
onBeforeUnmount(() => {
  stopRetry?.()
  window.removeEventListener('keydown', onTab)
})
</script>

<template>
  <Modal :open="visible" :title="title" size="wide" scroll-body :dismiss-on-overlay="false" @close="close">
    <div ref="bodyEl" class="space-y-3 p-4">
      <p v-if="hint" class="text-xs text-muted-foreground">{{ hint }}</p>

      <!-- Offer: the notes of that release, as text. -->
      <div
        v-if="offer && notes.length"
        tabindex="0"
        role="region"
        :aria-label="t('update.dialog.notesLabel')"
        class="max-h-[45vh] overflow-y-auto rounded-md border border-border p-3 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        <ul class="grid grid-cols-[max-content_1fr] items-start gap-x-2.5 gap-y-1.5">
          <li v-for="(item, i) in notes" :key="i" class="contents">
            <Badge :tone="KIND_TONE[item.kind]" size="xs" class="mt-px justify-center">{{ t(`whatsNew.kind.${item.kind}`) }}</Badge>
            <span class="min-w-0 break-words text-sm text-foreground leading-snug">{{ noteText(item, locale) }}</span>
          </li>
        </ul>
      </div>
      <div v-else-if="offer" class="flex flex-wrap items-center gap-x-3 gap-y-2">
        <p class="text-sm text-muted-foreground">{{ t('update.dialog.noNotes') }}</p>
        <Button v-if="releaseLink" variant="outline" size="xs" @click="openRelease">
          <ExternalLink class="h-3 w-3" />
          {{ t('update.dialog.releasePage') }}
        </Button>
      </div>

      <!-- Download and install under way. -->
      <div v-if="mode === 'downloading' || mode === 'installing'" class="space-y-2" role="status">
        <p v-if="percent !== null" class="text-right text-sm tabular-nums text-muted-foreground">{{ percent }}%</p>
        <div
          v-if="percent !== null"
          class="h-1.5 w-full overflow-hidden rounded-full bg-muted"
          role="progressbar"
          aria-valuemin="0"
          aria-valuemax="100"
          :aria-valuenow="percent"
          :aria-label="title"
        >
          <div class="h-full bg-primary transition-[width]" :style="{ width: `${percent}%` }" />
        </div>
        <Spinner v-if="spinning" size="md" class="text-muted-foreground" />
      </div>

      <p v-if="errorText" class="text-sm text-destructive break-words" role="alert">{{ errorText }}</p>
    </div>

    <template #footer>
      <Button
        v-for="b in buttons"
        :key="b.id"
        :variant="b.primary ? 'primary' : b.id === 'skip' ? 'ghost' : 'outline'"
        :disabled="b.disabled"
        :data-update-primary="b.primary || undefined"
        @click="onButton(b.id)"
      >
        {{ label(b) }}
      </Button>
    </template>
  </Modal>
</template>
