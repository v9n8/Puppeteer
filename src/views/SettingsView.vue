<script setup lang="ts">
// Settings: a screen of the main window (`/settings/<section>`) or, `windowed`,
// the body of its own window (views/SettingsWindow.vue, lib/settingsWindow) —
// where the user keeps it (lib/detachedScreens). The section nav (feature
// gating) and the active section. On the route the section is the URL; in the
// window, the `place` model. Each section lives in components/settings/ (or
// components/ for the older ones); the `settings` table form they share is
// created here (useSettingsForm) so its auto-save stops when the screen goes.
import { ref, nextTick, onMounted, onUnmounted, computed, provide, useId, watch } from 'vue'
import { onBeforeRouteLeave, onBeforeRouteUpdate, useRoute, useRouter } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useI18n } from 'vue-i18n'
import DetachButton from '@/components/app/DetachButton.vue'
import MergeBackButton from '@/components/app/MergeBackButton.vue'
import { Banner, BetaBadge, Button, InfoTip, Skeleton } from '@/components/ui'
import DevicesSettings, { type DevicesTab } from '@/components/DevicesSettings.vue'
import InboxApiSettings from '@/components/InboxApiSettings.vue'
import FeaturesSettings from '@/components/FeaturesSettings.vue'
import GeneralSettings from '@/components/settings/GeneralSettings.vue'
import ConnectionsSettings from '@/components/settings/ConnectionsSettings.vue'
import ChannelsSettings from '@/components/settings/ChannelsSettings.vue'
import EnginesSettings from '@/components/settings/EnginesSettings.vue'
import SessionDefaultsSettings from '@/components/settings/SessionDefaultsSettings.vue'
import TranslateSettings from '@/components/settings/TranslateSettings.vue'
import LimitsSettings, { type LimitsTab } from '@/components/settings/LimitsSettings.vue'
import StorageSettings from '@/components/settings/StorageSettings.vue'
import RoutingSettings, { type RoutingTab } from '@/components/settings/RoutingSettings.vue'
import SettingsSearch from '@/components/settings/SettingsSearch.vue'
import { revealSettingsRow } from '@/components/settings/revealSettingsRow'
import ResponseStylesSettings from '@/components/settings/ResponseStylesSettings.vue'
import FlagsSettings from '@/components/settings/FlagsSettings.vue'
import MemorySettings from '@/components/settings/MemorySettings.vue'
import AboutSettings from '@/components/settings/AboutSettings.vue'
import ModelSettings from '@/components/settings/ModelSettings.vue'
import McpSettings from '@/components/settings/McpSettings.vue'
import ShortcutsSettings, { type ShortcutsTab } from '@/components/settings/ShortcutsSettings.vue'
import { createSettingsForm } from '@/components/settings/useSettingsForm'
import { SETTINGS_OPEN_PLACE } from '@/composables/useOpenFeatures'
import { useConnectionSources } from '@/components/settings/useConnectionSources'
import { useGithubAccountsStore } from '@/stores/githubAccounts'
import { useGitlabAccountsStore } from '@/stores/gitlabAccounts'
import { useAwsAccountsStore } from '@/stores/awsAccounts'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { useFeaturesStore } from '@/stores/features'
import {
  SETTINGS_SECTIONS, resolveSettingsPlace, sectionBeta, settingsCrumbKeys, settingsHref, settingsLocation, settingsNav, settingsPlaceFromRoute,
  type SettingsPlace, type SettingsSectionId,
} from '@/lib/settingsSections'
import { openSettingsWindow } from '@/lib/settingsWindow'
import { errorText } from '@/lib/featureGate'
import type { ScreenTarget } from '@/lib/detachedScreens'
import type { ConnectionFilter } from '@/lib/connectionTypes'
import type { ChannelFilter } from '@/lib/channelTypes'
import type { SearchEntry } from '@/lib/settingsSearch'
import { useBudgetStore } from '@/stores/budget'

const props = defineProps<{
  /** Rendered in its own window: no router, the section is the `place` model. */
  windowed?: boolean
}>()
/** The window's section (windowed only; on the route the URL holds it). */
const windowPlace = defineModel<SettingsPlace>('place', { default: () => ({ section: 'general' }) })

const { t } = useI18n()
const route = useRoute()
const router = useRouter()

const budget = useBudgetStore()
const { loading, load } = createSettingsForm()

// The detailed subscription plan-usage breakdown now lives in the Stats view.
// Settings keeps the `plan_usage_updated` listener only to keep the budget badge
// (which derives from the same /usage data) in sync.
let unlistenPlanUsage: UnlistenFn | null = null
let unlistenBudgetStatus: UnlistenFn | null = null

const place = computed<SettingsPlace>(() =>
  props.windowed ? windowPlace.value : settingsPlaceFromRoute(route.params, route.query),
)
const activeSection = computed<SettingsSectionId>(() => place.value.section)

// A link with a tab or filter (`/settings/connections?type=google`, e.g. the
// "Google settings" button on the MCP Servers screen's built-in row) opens on it.
const devicesTab = ref<DevicesTab>('remote')
const shortcutsTab = ref<ShortcutsTab>('keymap')
const connectionsFilter = ref<ConnectionFilter>('all')
const channelsFilter = ref<ChannelFilter>('all')
// The Limits tab is not in the URL: the search sets it before it opens the section.
const limitsTab = ref<LimitsTab>('context')
// Same for Routing; it is unmounted when another section opens but this ref is not, so reset it there.
const routingTab = ref<RoutingTab>('config')
watch(place, (p) => {
  if (p.devicesTab) devicesTab.value = p.devicesTab
  if (p.shortcutsTab) shortcutsTab.value = p.shortcutsTab
  if (p.connectionsFilter) connectionsFilter.value = p.connectionsFilter
  // An unknown or missing `?type=` lands on All, not on the last filter.
  if (p.section === 'channels') channelsFilter.value = p.channelsFilter ?? 'all'
  if (p.section !== 'routing') routingTab.value = 'config'
}, { immediate: true })
// A link naming a row (`?row=`, e.g. the session bar's "Hooks off" popup) lights it once the
// section's settings are loaded; once per link, so a Retry reload does not light it again.
let revealedPlace: SettingsPlace | null = null
watch([place, loading], async ([p, busy]) => {
  if (busy || !p.row || p === revealedPlace) return
  revealedPlace = p
  await nextTick()
  revealSettingsRow(p.row)
}, { immediate: true })
// The window's MCP selection (the route carries `?id=` / `?new=1` in the main window).
const mcpSelection = computed(() =>
  place.value.mcpServerId || place.value.mcpNew ? { id: place.value.mcpServerId ?? null, isNew: !!place.value.mcpNew } : null,
)

/** Where the user is now, tab and filter included: what the other window opens on. */
const currentPlace = computed<SettingsPlace>(() => {
  const p: SettingsPlace = { section: activeSection.value }
  if (p.section === 'devices') p.devicesTab = devicesTab.value
  if (p.section === 'shortcuts') p.shortcutsTab = shortcutsTab.value
  if (p.section === 'connections' && connectionsFilter.value !== 'all') p.connectionsFilter = connectionsFilter.value
  if (p.section === 'channels' && channelsFilter.value !== 'all') p.channelsFilter = channelsFilter.value
  return p
})

// The Shortcuts tab is in the URL (`?tab=`), so a reload or a shared link keeps it.
watch(shortcutsTab, (tab) => {
  if (props.windowed || activeSection.value !== 'shortcuts' || route.query.tab === tab) return
  void router.replace(settingsLocation({ section: 'shortcuts', shortcutsTab: tab })).catch(() => {})
})

// Stores behind Connections (GitHub / GitLab / AWS), Claude and Codex: fetched here, before
// the skeleton goes, so their lists and the nav badge are filled on first paint.
// Connections fetches Azure and Google itself; the badge counts every enabled type.
const ghStore = useGithubAccountsStore()
const glStore = useGitlabAccountsStore()
const awsStore = useAwsAccountsStore()
const claudeStore = useClaudeAccountsStore()
const codexStore = useCodexAccountsStore()
const { total: connectionsCount } = useConnectionSources()

// A failed load leaves the form on its defaults; showing them (or saving them)
// would pass them off as the user's settings, so the screen offers Retry instead.
const loadError = ref<string | null>(null)

async function init() {
  loading.value = true
  loadError.value = null
  try {
    await load()
    await ghStore.fetch()
    await glStore.fetch()
    await awsStore.fetch()
    await claudeStore.fetch()
    await codexStore.fetch()
    budget.refresh()
    // ??=: a Retry must not register the listeners twice.
    unlistenPlanUsage ??= await listen<{ provider?: string }>('plan_usage_updated', (e) => {
      // Claude plan usage feeds the budget guardrail verdict — keep the badge synced.
      if (e.payload?.provider !== 'codex' && !budget.refreshingPlan) budget.refresh()
    })
    unlistenBudgetStatus ??= await listen('budget_status_updated', () => budget.refresh())
  } catch (e) {
    loadError.value = errorText(e, t)
  } finally {
    loading.value = false
  }
}

onMounted(init)

onUnmounted(() => {
  if (unlistenPlanUsage) unlistenPlanUsage()
  if (unlistenBudgetStatus) unlistenBudgetStatus()
})

// A section whose feature is off (AWS, Azure, Google) is hidden, and a group left
// empty loses its heading; when the open section is hidden (switched off meanwhile,
// or a deep link), fall back to General.
const features = useFeaturesStore()
const nav = computed(() => settingsNav(SETTINGS_SECTIONS, features.tree))
const visibleSections = computed(() => nav.value.flatMap((g) => g.sections))
// A row's Beta badge only describes the row button, so it needs an id the button can point at.
const betaIdBase = useId()
const betaDescId = (id: SettingsSectionId) => `${betaIdBase}-${id}`
watch([visibleSections, activeSection, () => features.loaded], ([list, active, loaded]) => {
  if (loaded && !list.some((s) => s.id === active)) void openPlace({ section: 'general' }, true)
}, { immediate: true })

// Leaving the Memory section (another section, another screen, the other
// window, closing the window) drops the editor's unsaved edits, so it asks
// first, like switching its file does.
const memory = ref<InstanceType<typeof MemorySettings> | null>(null)
// MCP is mounted only while shown: an unsaved server draft asks the same way (V3-51).
const mcp = ref<InstanceType<typeof McpSettings> | null>(null)
async function mayLeave(): Promise<boolean> {
  if (memory.value && !(await memory.value.mayDiscard())) return false
  return mcp.value ? mcp.value.mayDiscard() : true
}
/** Whether `mayLeave` would ask (the window raises itself first only then). */
function hasUnsaved(): boolean {
  return !!memory.value?.hasUnsaved() || !!mcp.value?.hasUnsaved()
}
if (!props.windowed) {
  onBeforeRouteUpdate((to, from) => (to.params.section === from.params.section ? true : mayLeave()))
  onBeforeRouteLeave(() => mayLeave())
}

/** Shows `next`: a route change here, the model in the window. `replace`: a fallback, nothing to ask. */
async function openPlace(next: SettingsPlace, replace = false): Promise<void> {
  if (props.windowed) {
    if (!replace && next.section !== activeSection.value && !(await mayLeave())) return
    windowPlace.value = next
    return
  }
  const loc = settingsLocation(next)
  await (replace ? router.replace(loc) : router.push(loc)).catch(() => {})
}
defineExpose({ openPlace, mayLeave, hasUnsaved })
// A "Turn on in Features" link inside a section opens here, not through the router (useOpenFeatures).
provide(SETTINGS_OPEN_PLACE, (next) => openPlace(next))

/** A search result: open its section (and tab), then scroll to and light the row. */
async function openSearchResult(entry: SearchEntry): Promise<void> {
  const next: SettingsPlace = { section: entry.section }
  const prevLimitsTab = limitsTab.value
  if (entry.tab) {
    if (entry.section === 'devices') next.devicesTab = entry.tab as 'remote' | 'backup'
    if (entry.section === 'shortcuts') next.shortcutsTab = entry.tab as 'palette' | 'keymap'
    if (entry.section === 'limits') limitsTab.value = entry.tab as LimitsTab
    if (entry.section === 'routing') routingTab.value = entry.tab as RoutingTab
  }
  await openPlace(next)
  // A refused leave (unsaved draft, user stays) must not leave the search tab behind for the next visit.
  if (entry.section === 'routing' && activeSection.value !== 'routing') routingTab.value = 'config'
  // Limits keeps its last tab on purpose, so a refused leave puts that tab back, not a default.
  if (entry.section === 'limits' && activeSection.value !== 'limits') limitsTab.value = prevLimitsTab
  if (!entry.isSection && activeSection.value === entry.section) {
    await nextTick()
    revealSettingsRow(entry.id)
  }
}

// Header / title bar: "Settings › group › section".
const crumb = computed(() => settingsCrumbKeys(activeSection.value).map((k) => t(k)))
// Main window: "Open in new window" moves Settings there, on the section shown.
const detachTarget: ScreenTarget = {
  screen: 'settings',
  path: '/settings',
  openWindow: () => openSettingsWindow(currentPlace.value),
}
// Own window: "Move back to main window" opens the main window on the section shown.
const mergePath = computed(() => settingsHref(settingsLocation(currentPlace.value)))
</script>

<template>
  <div class="flex flex-col h-full bg-background">
    <!-- Header (main window, 48px) or title bar (own window): "Settings › group › section".
         No close button: Settings is a screen, left through the sidebar like any other.
         The settings search (V3-58) sits before the button, in both. -->
    <div
      class="flex shrink-0 items-center gap-2 border-b border-border bg-card px-3"
      :class="windowed ? 'h-10' : 'h-12'"
    >
      <div class="flex min-w-0 flex-1 items-center gap-1 whitespace-nowrap">
        <h1 class="shrink-0 text-xs font-bold">{{ crumb[0] }}</h1>
        <span class="text-xs text-muted-foreground" aria-hidden="true">›</span>
        <span class="shrink-0 text-xs text-muted-foreground">{{ crumb[1] }}</span>
        <span class="text-xs text-muted-foreground" aria-hidden="true">›</span>
        <span class="min-w-0 truncate text-xs">{{ crumb[2] }}</span>
      </div>
      <SettingsSearch @pick="openSearchResult" />
      <MergeBackButton
        v-if="windowed"
        screen="settings"
        :path="mergePath"
        :confirm-leave="mayLeave"
      />
      <DetachButton v-else :target="detachTarget" :confirm-leave="mayLeave" />
    </div>

    <!-- Content -->
    <div class="flex-1 flex min-h-0">
      <!-- Section nav: on the card tone, since it sits right beside the app sidebar
           (sidebar tone); the open section like a sidebar item (accent + primary bar). -->
      <nav class="w-56 shrink-0 border-r border-border bg-card p-2 overflow-auto">
        <div v-for="g in nav" :key="g.id">
          <div class="mx-2 mb-1 mt-3 p-0 text-xs font-medium leading-[1.4] text-muted-foreground first:mt-1">
            {{ t(g.labelKey) }}
          </div>
          <button
            v-for="s in g.sections"
            :key="s.id"
            type="button"
            class="relative w-full flex items-center gap-2.5 h-8 px-2 mb-0.5 text-md rounded-sm transition-colors cursor-pointer text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            :class="activeSection === s.id
              ? 'bg-accent text-foreground font-medium before:absolute before:left-0 before:inset-y-1.5 before:w-0.5 before:rounded-full before:bg-primary'
              : 'text-muted-foreground hover:bg-accent hover:text-foreground'"
            :aria-current="activeSection === s.id ? 'page' : undefined"
            :aria-describedby="sectionBeta(s.id) ? betaDescId(s.id) : undefined"
            @click="openPlace({ section: s.id })"
          >
            <component
              :is="s.icon"
              class="h-4 w-4 shrink-0"
              :class="activeSection === s.id && 'text-primary'"
            />
            <span class="truncate" :title="t(s.labelKey)">{{ t(s.labelKey) }}</span>
            <span
              v-if="s.id === 'connections' && connectionsCount"
              class="ml-auto text-2xs tabular-nums text-muted-foreground"
            >{{ connectionsCount }}</span>
            <BetaBadge
              v-if="sectionBeta(s.id)"
              class="ml-auto"
              :tip="sectionBeta(s.id) === 'remote' ? t('settings.devicesBeta.notice') : undefined"
              :desc-id="betaDescId(s.id)"
            />
          </button>
        </div>
      </nav>

      <!-- Active section panel -->
      <div class="flex-1 overflow-auto px-4 pt-4 pb-8 min-[901px]:px-6 min-[901px]:pt-5 min-w-0">
        <!-- Loading skeleton -->
        <div v-if="loading" class="max-w-[832px] space-y-4">
          <Skeleton v-for="i in 3" :key="i" class="h-28 rounded-lg" />
        </div>

        <Banner v-else-if="loadError" tone="destructive" class="max-w-[832px]">
          {{ t('common.settingsLoadFailed', { error: loadError }) }}
          <template #actions>
            <Button variant="outline" size="xs" @click="init()">{{ t('common.retry') }}</Button>
          </template>
        </Banner>

        <div v-else class="max-w-[832px]">

        <GeneralSettings v-show="activeSection === 'general'" />
        <ConnectionsSettings v-show="activeSection === 'connections'" :active="activeSection === 'connections'" v-model:filter="connectionsFilter" />
        <ChannelsSettings v-if="activeSection === 'channels'" v-model:filter="channelsFilter" @open-place="openPlace($event)" />
        <EnginesSettings v-show="activeSection === 'engines'" @open-section="openPlace({ section: $event })" />
        <SessionDefaultsSettings v-show="activeSection === 'ai'" @open-section="openPlace({ section: $event })" />
        <ResponseStylesSettings v-if="activeSection === 'styles'" />
        <FlagsSettings v-if="activeSection === 'flags'" />
        <TranslateSettings v-show="activeSection === 'translate'" />
        <LimitsSettings v-show="activeSection === 'limits'" v-model:tab="limitsTab" />
        <RoutingSettings v-if="activeSection === 'routing'" v-model:tab="routingTab" />
        <StorageSettings v-if="activeSection === 'storage'" />

        </div>

        <!-- Memory: CLAUDE.md / AGENTS.md editor, wider than the forms. Kept mounted (v-show) so
             coming back doesn't re-read the file; leaving with unsaved edits asks first (mayLeave). -->
        <div v-if="!loading" v-show="activeSection === 'memory'" class="max-w-4xl">
          <MemorySettings ref="memory" />
        </div>

        <!-- MCP servers: a list-detail frame, as tall as the panel (no max-w). Mounted only while shown,
             so it reads the live list; leaving with an unsaved server asks first (mayLeave). -->
        <div v-if="!loading && activeSection === 'mcp'" class="flex h-full min-h-[28rem] flex-col gap-4">
          <div class="shrink-0">
            <div class="flex items-center gap-1.5">
              <h2 class="text-base font-semibold text-foreground">{{ t('settings.sections.mcp') }}</h2>
              <InfoTip :text="t('settings.mcp.description')" />
            </div>
          </div>
          <div class="min-h-0 flex-1 overflow-hidden rounded-lg border border-border">
            <McpSettings
              ref="mcp"
              :windowed="windowed"
              :selection="windowed ? mcpSelection : null"
              @open-section="openPlace(resolveSettingsPlace($event) ?? { section: 'general' })"
            />
          </div>
        </div>

        <!-- Remote Control + Sync & backup under their shared relay / device name / master password -->
        <div v-if="!loading && activeSection === 'devices'" class="max-w-4xl">
          <DevicesSettings v-model:tab="devicesTab" />
        </div>

        <!-- Inbox API for the Chrome extension (Slack thread links + translation). Mounted only while
             shown, so opening the section always reads the live port / status. -->
        <div v-if="!loading && activeSection === 'inbox'" class="max-w-4xl">
          <InboxApiSettings />
        </div>

        <!-- Module → prop switches. Mounted only while shown: it re-reads the tree on open. -->
        <div v-if="!loading && activeSection === 'features'" class="max-w-4xl">
          <FeaturesSettings :reveal="place.features" />
        </div>

        <!-- Which models each engine may use. Kept mounted (v-show) so unsaved switches survive
             a visit to another section (the Save dialog links to them); it re-reads the lists
             each time it is shown, and ⌘S saves only while it is. -->
        <div v-if="!loading && !loadError" v-show="activeSection === 'model'" class="max-w-4xl">
          <ModelSettings :active="activeSection === 'model'" />
        </div>

        <!-- Version, updates and release notes. Mounted only while shown, so `?release=` scrolls on open. -->
        <div v-if="!loading && activeSection === 'about'" class="max-w-4xl">
          <AboutSettings :release="place.release" />
        </div>

        <!-- Command palette (⌘K) and the menu's shortcuts, as two tabs. -->
        <div v-if="!loading && activeSection === 'shortcuts'" class="max-w-4xl">
          <ShortcutsSettings v-model:tab="shortcutsTab" />
        </div>
      </div>
    </div>
  </div>
</template>
