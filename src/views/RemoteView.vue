<script setup lang="ts">
// Remote control (Beta): drive Sessions from a phone through a relay the user hosts.
// One main job at a time (lib/remoteScreen): intro → setup → pair a phone → in use.
// Once set up, Overview · Activity · Settings tabs, the tab kept in `?tab=`.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useI18n } from 'vue-i18n'
import { Badge, Banner, BetaBadge, Button, PageHeader, Spinner } from '@/components/ui'
import RemoteIntro from '@/components/remote/RemoteIntro.vue'
import RemoteSetup from '@/components/remote/RemoteSetup.vue'
import RemoteOverview from '@/components/remote/RemoteOverview.vue'
import RemoteActivityLog from '@/components/remote/RemoteActivityLog.vue'
import RemoteSettingsTab from '@/components/remote/RemoteSettingsTab.vue'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { remoteTone } from '@/lib/remoteIndicator'
import { remoteChip, remoteScreen, remoteTabFromQuery, remoteTabQuery, type RemoteTab } from '@/lib/remoteScreen'
import type { SetupStep } from '@/lib/remoteSetup'
import { errorText } from '@/lib/featureGate'
import { onTablistKeydown } from '@/lib/tablistKeys'
import { logNavError } from '@/lib/globalErrors'

// Named like the other views, but deliberately not in App.vue's CACHED_VIEWS: it holds
// the status feed, and a kept-alive copy would keep it running off screen.
defineOptions({ name: 'RemoteView' })

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const store = useRemoteControlStore()

const setupStep = ref<SetupStep | null>(null)
const loadError = ref('')

// No clock of its own: the feed replaces `status` at least every 8 s, which re-reads the time.
const view = computed(() => remoteScreen({
  status: store.status,
  setupStep: setupStep.value,
  nowSecs: Math.floor(Date.now() / 1000),
}))
const inUse = computed(() => view.value.screen === 'pair' || view.value.screen === 'active')
const chip = computed(() => remoteChip(remoteTone(store.status), store.status?.reconnecting ?? false))

const tab = computed(() => remoteTabFromQuery(route.query.tab))
const tabs = computed<{ id: RemoteTab; label: string }[]>(() => [
  { id: 'overview', label: t('remote.page.tabs.overview') },
  { id: 'activity', label: t('remote.page.tabs.activity') },
  { id: 'settings', label: t('remote.page.tabs.settings') },
])

// Overview mounts on its first visit, then stays: a pairing panel makes a link when it
// mounts, so a hidden one must not exist (opened on `?tab=activity`, or Settings from setup).
const overviewSeen = ref(false)
watch(tab, (x) => {
  if (x === 'overview') overviewSeen.value = true
}, { immediate: true })

function select(id: RemoteTab) {
  router.replace({ query: remoteTabQuery(id) }).catch((err) => logNavError('remote.selectTab', err))
}

// Back to the intro (the token was deleted) or into setup: the next setup must not open on a tab.
watch(() => view.value.screen, (screen) => {
  if ((screen === 'intro' || screen === 'setup') && route.query.tab !== undefined) select('overview')
})

async function load() {
  loadError.value = ''
  try {
    await store.refreshStatus()
  } catch (e) {
    // The feed's own refresh drops errors, so a first load that fails says so here.
    loadError.value = errorText(e, t)
  }
}

function openSettingsTab() {
  setupStep.value = null
  select('settings')
}

let stopWatch: (() => void) | null = null
onMounted(() => {
  stopWatch = store.watchStatus()
  if (!store.status) void load()
})
onBeforeUnmount(() => stopWatch?.())
</script>

<template>
  <div class="flex h-full flex-col">
    <PageHeader :title="t('remote.page.title')">
      <template #meta>
        <BetaBadge :tip="t('remote.page.betaTip')" />
        <Badge v-if="inUse" :tone="chip.tone">{{ t(chip.key) }}</Badge>
      </template>
    </PageHeader>

    <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
    <div
      v-if="inUse"
      class="flex shrink-0 gap-1 bg-card px-4"
      role="tablist"
      :aria-label="t('remote.page.tablistLabel')"
      @keydown="onTablistKeydown"
    >
      <button
        v-for="x in tabs"
        :id="`remote-tab-${x.id}`"
        :key="x.id"
        type="button"
        role="tab"
        :aria-selected="tab === x.id"
        :aria-controls="tab === x.id ? 'remote-panel' : undefined"
        :tabindex="tab === x.id ? 0 : -1"
        class="-mb-px flex h-9 cursor-pointer items-center border-b-2 px-2.5 text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="tab === x.id
          ? 'border-primary text-foreground'
          : 'border-transparent text-muted-foreground hover:text-foreground'"
        @click="select(x.id)"
      >
        {{ x.label }}
      </button>
    </div>

    <div class="min-h-0 flex-1 overflow-y-auto">
      <div class="mx-auto w-full max-w-3xl p-6">
        <div v-if="view.screen === 'loading'" class="flex justify-center py-12">
          <div v-if="loadError" class="w-full space-y-3">
            <Banner tone="destructive" live>{{ t('remote.page.loadFailed') }} {{ loadError }}</Banner>
            <Button variant="outline" @click="load">{{ t('remote.page.retry') }}</Button>
          </div>
          <p v-else role="status" class="flex items-center gap-2 text-xs text-muted-foreground">
            <Spinner /> {{ t('remote.page.loading') }}
          </p>
        </div>

        <RemoteIntro v-else-if="view.screen === 'intro'" @start="setupStep = 1" />

        <RemoteSetup
          v-else-if="view.screen === 'setup' && setupStep !== null"
          :step="setupStep"
          @update:step="setupStep = $event"
          @exit="setupStep = null"
          @done="setupStep = null"
          @open-settings="openSettingsTab"
        />

        <div v-else id="remote-panel" role="tabpanel" :aria-labelledby="`remote-tab-${tab}`">
          <!-- Kept once mounted: an open pairing panel (its code and countdown) survives a tab switch. -->
          <RemoteOverview
            v-if="overviewSeen"
            v-show="tab === 'overview'"
            :screen="view.screen === 'active' ? 'active' : 'pair'"
            :paused="view.paused"
            :shown="tab === 'overview'"
            @open-settings="select('settings')"
          />
          <RemoteActivityLog v-if="tab === 'activity'" />
          <RemoteSettingsTab v-if="tab === 'settings'" />
        </div>
      </div>
    </div>
  </div>
</template>
