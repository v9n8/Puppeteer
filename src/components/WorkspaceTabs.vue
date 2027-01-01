<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { Ban, BarChart3, Check, ChevronDown, FolderOpen, Plus, Settings, X } from 'lucide-vue-next'
import { Button, ContextMenu, CountPill, DropdownItem, DropdownMenu, DropdownSeparator } from '@/components/ui'
import ColorSwatchGrid from '@/components/ColorSwatchGrid.vue'
import { useWorkspaceTabsStore } from '@/stores/workspaceTabs'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useProjectsStore } from '@/stores/projects'
import { useRunsStore } from '@/stores/runs'
import { useDragSort } from '@/composables/useDragSort'
import { useProjectSwitcher } from '@/composables/useProjectSwitcher'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useTabDiscard } from '@/composables/useTabDiscard'
import { useUnseenCounts } from '@/composables/useUnseenRuns'
import {
  PROJECT_ICONS, projectColor, projectIcon, projectTextClass, swatchClass,
  type ProjectColor, type ProjectIcon,
} from '@/lib/projectAppearance'
import { tabsToClose, type TabCloseScope } from '@/lib/projectSwitcher'
import { projectPageQuery } from '@/lib/projectSections'
import { statsSessionsPath } from '@/lib/statsTab'
import { useFeaturesStore } from '@/stores/features'
import { IS_MAC, effectiveKeymap } from '@/lib/appMenu'
import { NEW_SESSION_ACTION, formatAccelerator } from '@/lib/keymap'
import { logNavError } from '@/lib/globalErrors'

/**
 * Horizontal tab bar for fast switching between PROJECTS. One tab per open
 * project; switching runs inside a project is still done from RunView's History
 * list. Clicking a tab returns to the project's last-viewed run. Aggregate live
 * status (any run streaming / awaiting permission) is read from liveRuns.
 *
 * The only place that opens a project's sessions, so its right-click menu
 * (UX-51) carries what you'd do to a project from here: new session, close
 * tabs, view it, manage its sessions in Stats, recolour it, reveal it in Finder.
 */

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const { toastError } = useFeatureErrorToast()
const tabsStore = useWorkspaceTabsStore()
const live = useLiveRunsStore()
const projectsStore = useProjectsStore()
const features = useFeaturesStore()
const runsStore = useRunsStore()
const { newSession } = useProjectSwitcher()
const { confirmDiscardRuns } = useTabDiscard()
// Unread sessions per project (UX-107), every open tab, loaded or not.
const unreadCounts = useUnseenCounts()

const activeProjectId = computed(() =>
  typeof route.params.projectId === 'string' ? route.params.projectId : null,
)

function projectOf(projectId: string) {
  return projectsStore.projects.find((p) => p.id === projectId)
}

function projectName(projectId: string): string {
  return projectOf(projectId)?.name ?? t('misc.tabs.project')
}

/**
 * Each open project's icon (UX-08) and colour: the icon tinted with it, and the
 * status dot filled with it (UX-51) — a 13px tinted outline alone was barely
 * visible. A computed for the same reason as `states` below: a drag re-renders
 * the strip on every pointer frame.
 */
const tabLooks = computed(() => {
  const map: Record<string, { icon: Component; tint: string; swatch: string }> = {}
  for (const tab of tabsStore.tabs) {
    const p = projectOf(tab.projectId)
    const color = projectColor(p?.color)
    map[tab.projectId] = {
      icon: projectIcon(p?.icon),
      tint: projectTextClass(p?.color),
      swatch: color ? swatchClass(color) : '',
    }
  }
  return map
})

interface ProjectState {
  running: boolean
  pending: number
}

/**
 * Live status per open project, built in one pass over the sessions. A computed
 * rather than a per-tab helper so a drag — which re-renders the strip on every
 * pointer frame — doesn't re-scan every session four times per tab per frame.
 */
const states = computed(() => {
  const map: Record<string, ProjectState> = {}
  for (const tab of tabsStore.tabs) map[tab.projectId] = { running: false, pending: 0 }
  live.sessions.forEach((s) => {
    const st = map[s.projectId]
    if (!st) return
    if (s.status === 'running') st.running = true
    st.pending += s.permissionQueue.length
  })
  return map
})

function stateOf(projectId: string): ProjectState {
  return states.value[projectId] ?? { running: false, pending: 0 }
}

/**
 * The dot's fill: amber while a permission waits (it needs the user), else the
 * project's colour, else the old running / idle tones. Running is also shown by
 * the ping around the dot, so a coloured project loses nothing.
 */
function dotClass(projectId: string): string {
  if (stateOf(projectId).pending > 0) return 'bg-warning'
  return tabLooks.value[projectId]?.swatch || (stateOf(projectId).running ? 'bg-primary' : 'bg-muted-foreground/40')
}

function select(projectId: string) {
  if (projectId === activeProjectId.value) return
  const tab = tabsStore.tabs.find((t) => t.projectId === projectId)
  if (tab?.lastRunId) {
    router
      .push({ name: 'project-run-detail', params: { projectId, runId: tab.lastRunId } })
      .catch((err) => logNavError('workspaceTabs.openRun', err))
  } else {
    router.push({ name: 'project-run', params: { projectId } }).catch((err) => logNavError('workspaceTabs.openProject', err))
  }
}

// A closed project takes its Sessions' file viewers, and their unsaved edits, with it.
function projectOfRun(runId: string): string | undefined {
  return runsStore.runs.find((r) => r.id === runId)?.project_id
}

async function closeTab(projectId: string, e?: MouseEvent) {
  e?.stopPropagation()
  if (!(await confirmDiscardRuns((runId) => projectOfRun(runId) === projectId))) return
  const wasActive = projectId === activeProjectId.value
  const next = tabsStore.close(projectId)
  if (!wasActive) return
  if (next) {
    select(next.projectId)
  } else {
    router.push({ name: 'projects' }).catch((err) => logNavError('workspaceTabs.closeLast', err))
  }
}

/** Delete on a focused tab: focus moves to the tab taking its place (the previous one if it was last), not to <body>. */
async function closeTabByKey(projectId: string) {
  const index = tabsStore.tabs.findIndex((tab) => tab.projectId === projectId)
  await closeTab(projectId)
  if (tabsStore.has(projectId)) return
  await nextTick()
  const tabButtons = stripRef.value?.querySelectorAll<HTMLElement>('[data-drag-index] > button:first-of-type')
  if (!tabButtons?.length) return
  tabButtons[Math.min(index, tabButtons.length - 1)]?.focus()
}

/** Close other / right / all tabs. Losing the tab on screen lands on the one right-clicked. */
async function closeTabs(projectId: string, scope: TabCloseScope) {
  const ids = tabsToClose(tabsStore.tabs.map((tab) => tab.projectId), projectId, scope)
  if (!(await confirmDiscardRuns((runId) => ids.includes(projectOfRun(runId) ?? '')))) return
  const active = activeProjectId.value
  for (const id of ids) tabsStore.close(id)
  if (!active || !ids.includes(active)) return
  if (tabsStore.has(projectId)) select(projectId)
  else router.push({ name: 'projects' }).catch((err) => logNavError('workspaceTabs.closeActive', err))
}

// --- Drag & drop reorder ---------------------------------------------------
// The tab strip is a single-row case of the shared sortable; the whole tab is
// the handle (a tab is too small for a separate grip), so a press only becomes
// a drag past a few pixels of travel — below that it stays an ordinary click
// that switches project.
const stripRef = ref<HTMLElement | null>(null)
const { dragFrom, start: startDrag, itemStyle: tabStyle, clickWasDrag } = useDragSort({
  container: stripRef,
  onDrop: (from, to) => tabsStore.move(from, to),
})

/** Click after a drag means "drop here", not "switch to this project". */
function onTabClick(projectId: string) {
  if (clickWasDrag()) return
  select(projectId)
}

// --- Right-click menu ------------------------------------------------------
const menu = ref<{ projectId: string; x: number; y: number } | null>(null)
const menuProject = computed(() => (menu.value ? projectOf(menu.value.projectId) : undefined))
const menuIndex = computed(() =>
  menu.value ? tabsStore.tabs.findIndex((tab) => tab.projectId === menu.value?.projectId) : -1,
)

const newSessionShortcut = computed(() => {
  const accel = effectiveKeymap().get(NEW_SESSION_ACTION)
  return accel ? formatAccelerator(accel, IS_MAC) : ''
})

function openMenu(projectId: string, e: MouseEvent) {
  menu.value = { projectId, x: e.clientX, y: e.clientY }
}

// Opens the Projects screen on this project (its Overview tab, where the settings live).
function viewProject(projectId: string) {
  router.push({ path: '/projects', query: projectPageQuery(projectId) }).catch((err) => logNavError('workspaceTabs.viewProject', err))
}

// Opens Stats › Sessions filtered to this project: each Session's size, pick, move to the Trash.
function manageSessions(projectId: string) {
  router.push(statsSessionsPath(projectId)).catch((err) => logNavError('workspaceTabs.manageSessions', err))
}

async function setColor(color: ProjectColor | null) {
  const project = menuProject.value
  if (!project || projectColor(project.color) === color) return
  try {
    // Saves and refetches the projects, so the tab and the Projects list repaint at once.
    await projectsStore.updateAppearance(project, { color })
  } catch (e) {
    toastError(e, { summary: t('projects.appearanceFailed') })
  }
}

async function setIcon(icon: ProjectIcon | null) {
  const project = menuProject.value
  if (!project || (project.icon ?? null) === icon) return
  try {
    await projectsStore.updateAppearance(project, { icon })
  } catch (e) {
    toastError(e, { summary: t('projects.appearanceFailed') })
  }
}

async function openInFolder(path: string) {
  try {
    await projectsStore.openInFolder(path)
  } catch (e) {
    toastError(e, { summary: t('projects.openFolderFailed') })
  }
}

// --- Overflow ▾ ------------------------------------------------------------
// Shown only once the tabs no longer fit, listing every open tab to jump to.
// The strip's own size doesn't change as tabs are added past the row's width
// (only its scroll width does), so it is re-measured on tab changes too.
const overflowing = ref(false)

function measureOverflow() {
  const el = stripRef.value
  overflowing.value = !!el && el.scrollWidth > el.clientWidth + 1
}

let resizeObserver: ResizeObserver | null = null
watch(stripRef, (el) => {
  resizeObserver?.disconnect()
  resizeObserver = null
  if (!el || typeof ResizeObserver === 'undefined') return
  resizeObserver = new ResizeObserver(measureOverflow)
  resizeObserver.observe(el)
})
watch(
  () => tabsStore.tabs.map((tab) => projectName(tab.projectId)).join('\n'),
  measureOverflow,
  { flush: 'post' },
)
onBeforeUnmount(() => resizeObserver?.disconnect())

async function jumpTo(projectId: string) {
  select(projectId)
  await nextTick()
  const index = tabsStore.tabs.findIndex((tab) => tab.projectId === projectId)
  stripRef.value
    ?.querySelector<HTMLElement>(`[data-drag-index="${index}"]`)
    ?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
}
</script>

<template>
  <!-- Lives inside the app title bar (see App.vue), which owns the row's height,
       background and bottom border — hence none of those here. Not flex-1: the
       project switcher's button follows the last tab (or the overflow ▾); the
       strip still shrinks and scrolls once the tabs outgrow the row. -->
  <div v-if="tabsStore.tabs.length > 0" class="flex items-center gap-1 min-w-0 h-full">
    <div
      ref="stripRef"
      class="flex items-center gap-1 min-w-0 h-full overflow-x-auto overflow-y-hidden"
    >
      <!-- The pill: drag handle (measured and moved by useDragSort) around the tab button and its X.
           The tab button's `after` layer covers the whole pill below the content (isolate + -z-10),
           so clicks on the padding still hit the tab while the X and the pill tooltips stay on top. -->
      <div
        v-for="(tab, index) in tabsStore.tabs"
        :key="tab.projectId"
        :data-drag-index="index"
        class="group relative isolate flex h-7 min-w-0 shrink items-center gap-1.5 pr-2.5 border rounded-sm text-sm max-w-[200px] transition-colors select-none touch-none"
        :class="[
          tab.projectId === activeProjectId && 'font-medium',
          dragFrom === index
            ? 'border-border bg-card text-foreground shadow-md cursor-grabbing'
            : tab.projectId === activeProjectId
              ? 'border-border bg-card text-foreground cursor-pointer'
              : 'border-transparent text-muted-foreground hover:text-foreground hover:bg-accent cursor-pointer',
        ]"
        :style="tabStyle(index)"
        @pointerdown="startDrag(index, $event)"
      >
        <button
          type="button"
          class="flex min-w-0 flex-1 items-center gap-1.5 self-stretch pl-2.5 text-left after:absolute after:inset-0 after:-z-10 after:content-['']"
          :title="`${projectName(tab.projectId)} — ${t('misc.tabs.dragToReorder')}`"
          :aria-current="tab.projectId === activeProjectId ? 'page' : undefined"
          @click="onTabClick(tab.projectId)"
          @mousedown.middle.prevent
          @auxclick.middle="closeTab(tab.projectId, $event)"
          @contextmenu.prevent="openMenu(tab.projectId, $event)"
          @keydown.delete.prevent="closeTabByKey(tab.projectId)"
        >
          <!-- project colour dot; amber = awaiting permission, ping = running -->
          <span class="relative flex h-2 w-2 shrink-0">
            <span
              v-if="stateOf(tab.projectId).running"
              class="absolute inline-flex h-full w-full rounded-full opacity-60 animate-ping"
              :class="tabLooks[tab.projectId].swatch || 'bg-primary'"
            />
            <span class="relative inline-flex h-2 w-2 rounded-full" :class="dotClass(tab.projectId)" />
          </span>

          <component
            :is="tabLooks[tab.projectId].icon"
            class="h-[13px] w-[13px] shrink-0"
            :class="tabLooks[tab.projectId].tint || 'opacity-70'"
          />
          <!-- The hidden bold copy reserves the selected tab's width, so picking
               another tab does not shift the strip sideways. -->
          <span class="grid min-w-0">
            <span class="col-start-1 row-start-1 truncate">{{ projectName(tab.projectId) }}</span>
            <span class="invisible col-start-1 row-start-1 h-0 truncate font-medium" aria-hidden="true">{{ projectName(tab.projectId) }}</span>
          </span>

          <!-- pending-permission badge (summed across the project's runs) -->
          <CountPill
            v-if="stateOf(tab.projectId).pending > 0"
            tone="warning"
            :label="t('misc.tabs.waiting', { n: stateOf(tab.projectId).pending }, stateOf(tab.projectId).pending)"
          >{{ stateOf(tab.projectId).pending }}</CountPill>
          <!-- unread sessions: the info colour of History's unread dot, not the warning above -->
          <CountPill
            v-if="unreadCounts.get(tab.projectId)"
            tone="info"
            :label="t('misc.tabs.unread', { n: unreadCounts.get(tab.projectId) }, unreadCounts.get(tab.projectId) ?? 0)"
          >{{ unreadCounts.get(tab.projectId) }}</CountPill>
        </button>

        <!-- close: a sibling of the tab button, so it is its own Tab stop (no button inside a button).
             It sits outside the tab button, so it repeats the tab's middle / right-click handlers. -->
        <button
          type="button"
          class="flex h-4 w-4 items-center justify-center rounded shrink-0 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100 hover:bg-foreground/10 transition-opacity"
          :class="{ 'opacity-60': tab.projectId === activeProjectId }"
          :aria-label="t('misc.tabs.closeTab')"
          @pointerdown.stop
          @click="closeTab(tab.projectId, $event)"
          @mousedown.middle.prevent
          @auxclick.middle="closeTab(tab.projectId, $event)"
          @contextmenu.prevent="openMenu(tab.projectId, $event)"
        >
          <X class="h-3 w-3" />
        </button>
      </div>
    </div>

    <DropdownMenu v-if="overflowing" align="left">
      <template #trigger>
        <Button
          variant="ghost"
          size="icon-sm"
          class="shrink-0"
          :title="t('misc.tabs.allTabs')"
          :aria-label="t('misc.tabs.allTabs')"
        >
          <ChevronDown class="h-4 w-4" />
        </Button>
      </template>
      <DropdownItem v-for="tab in tabsStore.tabs" :key="tab.projectId" @click="jumpTo(tab.projectId)">
        <span class="h-2 w-2 shrink-0 rounded-full" :class="dotClass(tab.projectId)" />
        <span class="max-w-[240px] truncate" :title="projectName(tab.projectId)">{{ projectName(tab.projectId) }}</span>
        <Check
          v-if="tab.projectId === activeProjectId"
          class="ml-auto h-3.5 w-3.5 shrink-0 text-primary"
        />
      </DropdownItem>
    </DropdownMenu>

    <ContextMenu :open="!!menu" :x="menu?.x ?? 0" :y="menu?.y ?? 0" @close="menu = null">
      <template v-if="menu">
        <DropdownItem @click="newSession(menu.projectId)">
          <Plus class="h-3.5 w-3.5 shrink-0" />
          {{ t('projectSwitcher.newSession') }}
          <kbd v-if="newSessionShortcut" class="ml-auto shrink-0 pl-4 font-sans text-2xs text-muted-foreground">{{ newSessionShortcut }}</kbd>
        </DropdownItem>
        <DropdownSeparator />
        <DropdownItem @click="closeTab(menu.projectId)">
          <X class="h-3.5 w-3.5 shrink-0" />
          {{ t('misc.tabs.closeTab') }}
        </DropdownItem>
        <DropdownItem :disabled="tabsStore.tabs.length < 2" @click="closeTabs(menu.projectId, 'others')">
          <span class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          {{ t('misc.tabs.closeOthers') }}
        </DropdownItem>
        <DropdownItem
          :disabled="menuIndex === -1 || menuIndex === tabsStore.tabs.length - 1"
          @click="closeTabs(menu.projectId, 'right')"
        >
          <span class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          {{ t('misc.tabs.closeRight') }}
        </DropdownItem>
        <DropdownItem @click="closeTabs(menu.projectId, 'all')">
          <span class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          {{ t('misc.tabs.closeAll') }}
        </DropdownItem>
        <DropdownSeparator />
        <DropdownItem :disabled="!menuProject" @click="viewProject(menu.projectId)">
          <Settings class="h-3.5 w-3.5 shrink-0" />
          {{ t('misc.tabs.viewProject') }}
        </DropdownItem>
        <DropdownItem v-if="features.isOn('usage.stats')" :disabled="!menuProject" @click="manageSessions(menu.projectId)">
          <BarChart3 class="h-3.5 w-3.5 shrink-0" />
          {{ t('misc.tabs.manageSessions') }}
        </DropdownItem>
        <template v-if="menuProject">
          <DropdownSeparator />
          <div class="px-2.5 py-1.5">
            <p class="mb-1.5 text-sm font-medium text-muted-foreground">{{ t('projectDetail.colorLabel') }}</p>
            <!-- 6 × 2 grid + "clear" on the right, top-aligned: 188 + 4 + 28px fits the 250px menu. -->
            <div class="flex items-start gap-1">
              <ColorSwatchGrid :selected="projectColor(menuProject.color)" @select="setColor" />
              <button
                type="button"
                class="flex h-7 w-7 items-center justify-center rounded text-muted-foreground transition-colors hover:bg-accent hover:text-foreground cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:opacity-40 disabled:pointer-events-none"
                :disabled="!projectColor(menuProject.color)"
                :title="t('misc.tabs.clearColor')"
                :aria-label="t('misc.tabs.clearColor')"
                @click="setColor(null)"
              >
                <Ban class="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
          <div class="px-2.5 pb-1.5">
            <p class="mb-1.5 text-sm font-medium text-muted-foreground">{{ t('projectDetail.iconLabel') }}</p>
            <div class="flex w-0 min-w-full flex-wrap items-center">
              <button
                v-for="icon in PROJECT_ICONS"
                :key="icon"
                type="button"
                class="flex h-7 w-7 items-center justify-center rounded transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
                :class="menuProject.icon === icon
                  ? 'bg-primary/10 text-primary'
                  : 'text-muted-foreground hover:bg-accent hover:text-foreground'"
                :title="t(`projectDetail.icons.${icon}`)"
                :aria-label="t(`projectDetail.icons.${icon}`)"
                :aria-pressed="menuProject.icon === icon"
                @click="setIcon(icon)"
              >
                <component :is="projectIcon(icon)" class="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                class="flex h-7 w-7 items-center justify-center rounded text-muted-foreground transition-colors hover:bg-accent hover:text-foreground cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:opacity-40 disabled:pointer-events-none"
                :disabled="!menuProject.icon"
                :title="t('misc.tabs.clearIcon')"
                :aria-label="t('misc.tabs.clearIcon')"
                @click="setIcon(null)"
              >
                <Ban class="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
          <DropdownSeparator />
          <DropdownItem @click="openInFolder(menuProject.path)">
            <FolderOpen class="h-3.5 w-3.5 shrink-0" />
            {{ t('projects.openFolder') }}
          </DropdownItem>
        </template>
      </template>
    </ContextMenu>
  </div>
</template>
