<script setup lang="ts">
// The main window's sidebar: three headed groups (Work / My work / Agent), the
// docks, and a footer with Stats, Trash, Settings and the version. App.vue
// decides its form (`mode`): the full 216px column, or a 52px icon rail (same
// entries, labels as tooltips).
import { computed, onMounted, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useI18n } from 'vue-i18n'
import { getVersion } from '@tauri-apps/api/app'
import { HeartPulse, PanelLeft, Trash2 } from 'lucide-vue-next'
import { useProjectsStore } from '@/stores/projects'
import { useFeaturesStore } from '@/stores/features'
import { useUILayoutStore } from '@/stores/uiLayout'
import { usePrInboxStore } from '@/stores/prInbox'
import { useGithubMentionsStore } from '@/stores/githubMentions'
import { useConfigHealthStore } from '@/stores/configHealth'
import ActiveRunsDock from '@/components/ActiveRunsDock.vue'
import BackgroundProcessesDock from '@/components/processes/BackgroundProcessesDock.vue'
import RemoteIndicator from '@/components/RemoteIndicator.vue'
import SidebarNavItem from '@/components/app/SidebarNavItem.vue'
import SidebarRailRuns from '@/components/app/SidebarRailRuns.vue'
import { Button } from '@/components/ui'
import type { NavBadge } from '@/components/app/SidebarBadge.vue'
import { NAV_ROUTES, type NavRoute } from '@/lib/navigation'
import type { SidebarMode } from '@/lib/sidebarMode'
import { navActive, sidebarGroups, type SidebarSource } from '@/lib/sidebarNav'
import { prInboxBadgeCount } from '@/lib/prInboxFilters'
import { PR_INBOX_PATH } from '@/lib/prInboxWindow'
import { MENTIONS_PATH, mentionBadgeCount } from '@/lib/githubMentions'
import { healthBadge } from '@/lib/configHealth'
import { logNavError } from '@/lib/globalErrors'
import { useOpenModes } from '@/composables/useOpenModes'

const props = defineProps<{
  mode: SidebarMode
}>()
const rail = computed(() => props.mode === 'rail')

const route = useRoute()
const router = useRouter()
const projectsStore = useProjectsStore()
const features = useFeaturesStore()
const uiLayout = useUILayoutStore()
const prInbox = usePrInboxStore()
const mentions = useGithubMentionsStore()
const configHealth = useConfigHealthStore()
const { t } = useI18n()
const { isInOwnWindow } = useOpenModes()

// App version shown in the sidebar footer; read from Tauri so it always matches
// the packaged build (tauri.conf.json) instead of a hardcoded string.
const appVersion = ref('')
onMounted(async () => {
  try {
    appVersion.value = await getVersion()
  } catch {
    // Ignore (e.g. running outside the Tauri shell during dev in a browser).
  }
})

// The "PR Reviews" and "Mentions" badges follow the backend's rounds even while
// the screen was never opened (each store reads the cache, then the broadcasts).
onMounted(() => { void prInbox.startSync(); void mentions.startSync() })

interface Entry extends SidebarSource {
  label: string
  icon: NavRoute['icon']
  /** Route to go to; unset for a window button. */
  to?: string
  /** Opens a window instead of navigating. */
  action?: () => unknown
  screen?: NavRoute['screen']
  beta?: NavRoute['beta']
}

// Secret notes is the Secret scope of Notes (⌘K and the Window menu still name it).
// Trash is reached from here and the palette; Config health from here and its popup.
const extras = computed<Entry[]>(() => [
  { id: '/health', group: 'foot', label: t('nav.configHealth'), icon: HeartPulse, to: '/health' },
  { id: '/trash', group: 'foot', label: t('nav.trash'), icon: Trash2, to: '/trash' },
])

// Same routes as the native "Go" menu and ⌘K (see lib/navigation). Until the
// feature switches load only ungated entries show, so a gated one never flashes.
const groups = computed(() => {
  const routes: Entry[] = NAV_ROUTES.map((r) => ({
    id: r.path,
    group: r.group,
    feature: r.feature,
    sidebar: r.sidebar,
    label: t(r.labelKey),
    icon: r.icon,
    to: r.path,
    screen: r.screen,
    beta: r.beta,
  }))
  return sidebarGroups([...routes, ...extras.value], features.loaded ? features.tree : [])
})
const mainGroups = computed(() => groups.value.filter((g) => g.id !== 'foot'))
const footItems = computed(() => groups.value.find((g) => g.id === 'foot')?.items ?? [])

function badgeFor(id: string): NavBadge | null {
  if (id === '/projects') {
    return { count: projectsStore.conflicts.length + projectsStore.ruleConflicts.length, tone: 'warning' }
  }
  // Hidden with the nav item itself while the PR Inbox switch is off (sidebarGroups).
  if (id === PR_INBOX_PATH) {
    return { count: prInboxBadgeCount(prInbox.items, prInbox.hideBots, prInbox.botLogins, prInbox.hiddenPrs), tone: 'default' }
  }
  // Mentions not opened yet; hidden with the nav item while its switch is off.
  if (id === MENTIONS_PATH) return { count: mentionBadgeCount(mentions.rows), tone: 'default' }
  if (id === '/health') return healthBadge(configHealth.issues)
  return null
}

// The rail drops the number from the icon; it moves into the tooltip.
function badgeTip(id: string): string | undefined {
  const b = badgeFor(id)
  if (!b || b.count <= 0) return undefined
  const key = id === PR_INBOX_PATH ? 'nav.rail.prInbox'
    : id === MENTIONS_PATH ? 'nav.rail.githubMentions'
    : id === '/health' ? 'nav.rail.configHealth'
    : 'nav.rail.conflicts'
  return t(key, { n: b.count }, b.count)
}
</script>

<template>
  <aside
    class="app-sidebar shrink-0 overflow-hidden bg-sidebar border-r border-border"
    :class="rail ? 'w-[52px]' : 'w-[216px]'"
  >
    <div class="h-full flex flex-col" :class="rail ? 'w-[52px]' : 'w-[216px]'">
      <!-- Top row: the collapse / expand button lives here so it keeps its place
           on the sidebar when the sidebar flips between full and rail. -->
      <div class="flex h-9 shrink-0 items-center px-2" :class="rail ? 'justify-center' : 'justify-end'">
        <Button
          variant="ghost"
          size="icon-sm"
          class="shrink-0"
          :title="rail ? t('menu.showSidebar') : t('menu.hideSidebar')"
          :aria-label="rail ? t('menu.showSidebar') : t('menu.hideSidebar')"
          @click="uiLayout.toggleSidebar()"
        >
          <PanelLeft class="h-4 w-4" />
        </Button>
      </div>
      <nav
        class="flex-1 min-h-0 overflow-y-auto pb-2.5"
        :class="rail ? 'px-2 space-y-1' : 'px-2 space-y-3'"
      >
        <section
          v-for="(group, i) in mainGroups"
          :key="group.id"
          :class="rail ? ['space-y-0.5', i > 0 && 'border-t border-border pt-1'] : 'flex flex-col gap-0.5'"
        >
          <h2 v-if="group.labelKey && !rail" class="mb-0.5 px-2 text-sm font-semibold text-muted-foreground">
            {{ t(group.labelKey) }}
          </h2>
          <SidebarNavItem
            v-for="item in group.items"
            :key="item.id"
            :label="item.label"
            :icon="item.icon"
            :to="item.to"
            :action="item.action"
            :active="navActive(item.id, route.path)"
            :in-own-window="!!item.screen && isInOwnWindow(item.screen)"
            :badge="badgeFor(item.id)"
            :compact="rail"
            :badge-tip="badgeTip(item.id)"
            :beta="item.beta"
          />
        </section>
      </nav>

      <!-- The rail has no room for the docks: one icon stands in for the runs. -->
      <div v-if="rail" class="px-2 pb-1">
        <SidebarRailRuns />
      </div>
      <template v-else>
        <!-- App-wide monitor of concurrent runs + permission center -->
        <ActiveRunsDock :mode="uiLayout.dockMode" @toggle="uiLayout.toggleDock()" />

        <!-- Warning row while processes outlive their session -->
        <BackgroundProcessesDock />
      </template>

      <!-- Stats, Trash, Settings: kept at the bottom whatever the nav scrolls. -->
      <div class="space-y-0.5 px-2 pb-1.5" :class="rail && 'border-t border-border pt-1'">
        <SidebarNavItem
          v-for="item in footItems"
          :key="item.id"
          :label="item.label"
          :icon="item.icon"
          :to="item.to"
          :action="item.action"
          :active="navActive(item.id, route.path)"
          :in-own-window="!!item.screen && isInOwnWindow(item.screen)"
          :badge="badgeFor(item.id)"
          :compact="rail"
          :badge-tip="badgeTip(item.id)"
          :beta="item.beta"
        />
      </div>

      <!-- Version footer; the rail keeps only the Remote dot. -->
      <div
        class="mb-2 flex items-center"
        :class="rail ? 'justify-center' : 'justify-between gap-2 mx-4'"
      >
        <!-- Drawn 13px tall; the ::after pad keeps a 28px+ hit area. -->
        <button
          v-if="appVersion && !rail"
          type="button"
          class="relative font-mono text-xs leading-none text-muted-foreground after:absolute after:-inset-2 hover:text-foreground hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :title="t('about.openHint')"
          @click="router.push('/settings/about').catch((err) => logNavError('sidebar.about', err))"
        >
          v{{ appVersion }}
        </button>
        <!-- This machine's Remote Control dot; it hides itself when Remote Control is off. -->
        <RemoteIndicator :compact="rail" />
      </div>
    </div>
  </aside>
</template>
