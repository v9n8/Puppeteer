<script setup lang="ts">
// Settings › System › About: the app card (logo, name, version), the Updates
// card (a manual check beside the one at launch; shows the backend's update
// state, the same as the update dialog, through composables/useUpdateCheck, with
// the button of that state) and What's new (the bundled release notes,
// lib/whatsNew, one block per release). `?release=<version>` opens that release
// and scrolls to it (the launch toast's "See what's new").
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { getVersion } from '@tauri-apps/api/app'
import { openUrl } from '@tauri-apps/plugin-opener'
import { ChevronRight, ExternalLink, RefreshCw } from 'lucide-vue-next'
import { Badge, Button, Card, InfoTip, ToggleSwitch } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { logIgnored } from '@/lib/globalErrors'
import { invoke } from '@/lib/tauri'
import { CMD_SET_FEATURE, type FeatureTree } from '@/lib/featureGate'
import { formatDate, formatDateTimeFull } from '@/lib/dateFormat'
import { useFeaturesStore } from '@/stores/features'
import { useUpdateCheck } from '@/composables/useUpdateCheck'
import { updateLine } from '@/lib/updateStatus'
import { KIND_TONE, RELEASES, kindCounts, noteText, type Release } from '@/lib/whatsNew'

const { t, locale } = useI18n()
const { toastError } = useFeatureErrorToast()
const REPO_URL = 'https://github.com/v9n8/Puppeteer'

function openRepo() {
  openUrl(REPO_URL).catch((err) => {
    logIgnored('about.openRepo', err)
    toastError(err, { summary: t('common.openLinkFailed') })
  })
}

const props = defineProps<{ release?: string }>()
const features = useFeaturesStore()
const { state, lastCheckedAt, checking, checkError, working, init, check, start, installStaged, restart, retry } = useUpdateCheck()

// Read from Tauri so it always matches the packaged build (tauri.conf.json).
const appVersion = ref('')
onMounted(async () => {
  try {
    appVersion.value = await getVersion()
  } catch {
    // Ignore (e.g. running outside the Tauri shell during dev in a browser).
  }
})

// This window's copy of the backend state: the card shows what the main window found, too.
void init()

const line = computed(() =>
  updateLine(
    {
      state: state.value,
      enabled: features.isOn('app.auto_update'),
      checking: checking.value,
      checkError: checkError.value,
      working: working.value,
      lastCheckedAt: lastCheckedAt.value,
    },
    t,
    // With the date: the last check is at launch, which can be days ago.
    formatDateTimeFull,
  ),
)

const actionLabel = computed(() => {
  switch (line.value.action) {
    case 'update':
      return line.value.actionBusy ? t('update.installing') : t('update.install')
    case 'install_reopen':
      return t('update.installReopen')
    case 'restart':
      return t('update.restart')
    case 'retry':
      return t('common.retry')
    default:
      return ''
  }
})

function runAction() {
  const s = state.value
  switch (line.value.action) {
    case 'update':
      if (s.phase === 'available') void start(s.version)
      break
    case 'install_reopen':
      void installStaged()
      break
    case 'restart':
      void restart()
      break
    case 'retry':
      void retry()
      break
  }
}

// The same `app.auto_update` switch as Settings › Features (one state, the store's tree).
const switching = ref(false)
async function setAutoUpdate() {
  if (switching.value) return
  switching.value = true
  try {
    features.tree = await invoke<FeatureTree>(CMD_SET_FEATURE, { id: 'app.auto_update', enabled: !features.isOn('app.auto_update') })
  } catch (e) {
    toastError(e, { summary: t('about.autoUpdateFailed') })
  } finally {
    switching.value = false
  }
}

// The newest release is open, older ones folded; the toast's link opens its own.
const releaseKey = (r: Release) => r.version || 'next'
const openKeys = ref<Set<string>>(new Set(RELEASES.slice(0, 1).map(releaseKey)))
function toggle(r: Release) {
  const next = new Set(openKeys.value)
  if (!next.delete(releaseKey(r))) next.add(releaseKey(r))
  openKeys.value = next
}

watch(
  () => props.release,
  async (v) => {
    if (typeof v !== 'string') return
    const hit = RELEASES.find((r) => r.version === v)
    if (hit) openKeys.value = new Set([...openKeys.value, releaseKey(hit)])
    await nextTick()
    const target = (hit && document.getElementById(`release-${releaseKey(hit)}`)) || document.getElementById('about-whats-new')
    target?.scrollIntoView({ block: 'start', behavior: 'smooth' })
  },
  { immediate: true },
)

function summary(r: Release): string {
  return kindCounts(r).map((c) => t(`whatsNew.count.${c.kind}`, { n: c.count })).join(' · ')
}
</script>

<template>
  <div class="space-y-4">
    <!-- The app -->
    <Card body-class="flex flex-col items-center text-center p-6" data-settings-id="about-version">
      <img src="/logo.png" alt="Puppeteer" class="h-14 w-14 rounded-2xl mb-4" />
      <div class="flex items-center gap-1">
        <h2 class="text-xl font-bold tracking-tight">Puppeteer</h2>
        <InfoTip :text="t('about.openRepo')">
          <template #trigger>
            <Button variant="ghost" size="icon-xs" :aria-label="t('about.openRepo')" @click="openRepo">
              <ExternalLink class="h-3.5 w-3.5" />
            </Button>
          </template>
        </InfoTip>
      </div>
      <Badge v-if="appVersion" class="mt-2 px-2 py-0.5 text-2xs font-mono font-medium">v{{ appVersion }}</Badge>
    </Card>

    <!-- Updates -->
    <Card body-class="space-y-3 p-4" data-settings-id="about-updates">
      <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
        <span class="text-sm text-foreground tabular-nums">{{ line.lastChecked }}</span>
        <Button
          variant="outline"
          size="xs"
          :disabled="line.check !== 'check' || line.actionBusy"
          @click="check()"
        >
          <RefreshCw class="h-3 w-3" :class="line.check === 'checking' && 'animate-spin'" />
          {{ line.check === 'checking' ? t('about.checking') : t('about.check') }}
        </Button>
      </div>
      <!-- What the update state says, with the button of that state beside it. -->
      <div v-if="line.text" class="flex items-center gap-3">
        <p class="min-w-0 flex-1 text-xs text-muted-foreground" role="status">{{ line.text }}</p>
        <Button v-if="line.action !== 'none'" size="xs" :disabled="line.actionBusy" @click="runAction">
          {{ actionLabel }}
        </Button>
      </div>
      <div class="flex items-center gap-1.5">
        <!-- The tip sits outside the label, so clicking it never flips the switch. -->
        <label class="flex items-center gap-3 text-sm text-foreground">
          <ToggleSwitch
            size="md"
            :checked="features.isOn('app.auto_update')"
            :loading="switching"
            :disabled="switching || !features.loaded"
            :label="t('about.notifyUpdates')"
            @toggle="setAutoUpdate"
          />
          <span>{{ t('about.notifyUpdates') }}</span>
        </label>
        <InfoTip :text="t('update.card.onLaunch')" />
      </div>
    </Card>

    <!-- What's new: one block per release, the newest (the one in use) first. -->
    <div id="about-whats-new" class="space-y-2" data-settings-id="about-whatsNew">
      <Card v-if="RELEASES.length === 0" body-class="p-4">
        <p class="text-sm text-muted-foreground">{{ t('about.noNotes') }}</p>
      </Card>
      <Card v-for="r in RELEASES" :id="`release-${releaseKey(r)}`" :key="releaseKey(r)">
        <button
          type="button"
          class="flex w-full min-h-[44px] items-center gap-2 px-4 py-2.5 text-left hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          :aria-expanded="openKeys.has(releaseKey(r))"
          @click="toggle(r)"
        >
          <ChevronRight
            class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform"
            :class="openKeys.has(releaseKey(r)) && 'rotate-90'"
          />
          <span class="text-sm font-semibold text-foreground">
            {{ r.version ? t('about.release', { version: r.version }) : t('about.nextRelease') }}
          </span>
          <span class="text-xs text-muted-foreground tabular-nums">{{ formatDate(r.date) || r.date }}</span>
          <span class="ml-auto text-xs text-muted-foreground">{{ summary(r) }}</span>
        </button>
        <!-- Two columns: the label column takes the widest label, so every line of
             text starts at the same edge whatever the language. -->
        <ul v-if="openKeys.has(releaseKey(r))" class="grid grid-cols-[max-content_1fr] items-start gap-x-2.5 gap-y-1.5 px-4 pb-4 pl-10">
          <li v-for="(item, i) in r.items" :key="i" class="contents">
            <Badge :tone="KIND_TONE[item.kind]" size="xs" class="mt-px justify-center">{{ t(`whatsNew.kind.${item.kind}`) }}</Badge>
            <span class="text-sm text-foreground leading-snug">{{ noteText(item, locale) }}</span>
          </li>
        </ul>
      </Card>
    </div>
  </div>
</template>
