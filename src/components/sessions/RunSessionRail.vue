<script setup lang="ts">
// Left rail of the run screen: Session tab (new session, sync sessions,
// History list) and Files tab. RunView hides it in focus mode and in a
// session pop-out. State lives in useRunSession.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { runActivityAt } from '@/stores/runs'
import {
  Clock, MessageSquare, X, ShieldQuestion, MessageCircleQuestion, Pin,
  Shield, Pencil, Check, FolderTree, MoreHorizontal, Search, Network, Plus,
  ChevronLeft, ChevronRight, RefreshCw, GitCompareArrows,
} from 'lucide-vue-next'
import RunActionItems from '@/components/RunActionItems.vue'
import HistoryFlagFilter from '@/components/sessions/HistoryFlagFilter.vue'
import HistoryViewTabs from '@/components/sessions/HistoryViewTabs.vue'
import HistoryUnseenDot from '@/components/sessions/HistoryUnseenDot.vue'
import { useUnseenRunIds } from '@/composables/useUnseenRuns'
import MultiSelectBar from '@/components/sessions/MultiSelectBar.vue'
import FileTree from '@/components/FileTree.vue'
import CompareStartDialog from '@/components/compare/CompareStartDialog.vue'
import { useCompareDialog } from '@/components/compare/useCompareDialog'
import { Button, Input, DropdownMenu, ContextMenu } from '@/components/ui'
import { projectTileClass, swatchClass } from '@/lib/projectAppearance'
import { treePathIn } from '@/lib/sessionPaths'
import { enterUnlessIme, isImeKey } from '@/lib/imeKey'
import { compareGate, compareGroupsOf } from '@/lib/compareGroup'
import { WORKTREE_FEATURE } from '@/lib/worktreeScripts'
import { useFeaturesStore } from '@/stores/features'
import { useRunSession } from './useRunSession'
import { useSessionSync } from './useSessionSync'
import { useSessionRowDrag } from './useSessionRowDrag'
import SessionDragGhost from './SessionDragGhost.vue'

const { t } = useI18n()
const session = useRunSession()
const {
  runsStore, project, currentRunId, runLabel, sessionListEl, historyDensity,
  leftTab, runIsRunning,
  runIcon, runStatusTitle, runWorkerCount, runRefIcon, runRefTitle, runRelativeTime,
  runDenseTooltip, runIconColorClass, runAccountLabel, runModelLabel, runStarted,
  runTimestamp, runTimestampFull, sessionSearch, runFlag, filteredRuns, pagedRuns, goToHistoryPage, isProtectedByConductor, pendingRequest,
  actionsMenuRunId, contextMenu, contextMenuRun, openRowMenu, closeRowMenu, renamingRunId, renameDraft,
  setRenameInputRef, cancelRename, commitRename, runActionProps, runActionHandlers,
  creatingSession, handleNewSession, openFile, sessionRoot,
  selectedCount, selectedRuns, isSelected, onRowClick,
} = session
const { onRowPointerDown, onRowClick: onRowClickUnlessDragged } = useSessionRowDrag({ selectedRuns, label: runLabel, onRowClick })
const { syncingSessions, canSyncSessions, syncTitle, syncSessions } = useSessionSync(session)
const unseenIds = useUnseenRunIds()

// Compare across models: shown while worktrees are on; the form says why a
// project cannot branch. History rows of a group open its Compare screen.
const features = useFeaturesStore()
const { openCompare } = useCompareDialog()
const compareOpen = ref(false)
const compareVisible = computed(() => compareGate(features.isOn(WORKTREE_FEATURE), null).visible)
const compareGroups = computed(() => compareGroupsOf(runsStore.runs))

// The tree lists the Project: a click shows that file, even for a worker whose
// tabs read from its worktree.
function openTreeFile(path: string) {
  const root = project.value?.path
  if (root) openFile(treePathIn(root, path, sessionRoot.value, root) ?? path)
}

// Shift+F10 / the Menu key on a focused row opens the row menu beside the row.
function onRowKeydown(ev: KeyboardEvent, runId: string) {
  if (ev.key !== 'ContextMenu' && !(ev.shiftKey && ev.key === 'F10')) return
  ev.preventDefault()
  const rect = (ev.currentTarget as HTMLElement).getBoundingClientRect()
  openRowMenu(runId, rect.left + 24, rect.bottom - 8)
}
</script>

<template>
  <div class="w-[272px] max-[1099px]:w-60 shrink-0 border-r border-border flex flex-col overflow-hidden bg-card">

    <!-- Rail tab switcher: Session (controls + history) vs Files (tree). -->
    <div class="flex h-10 shrink-0 border-b border-border text-xs">
      <button
        class="flex-1 flex h-10 -mb-px items-center justify-center gap-1.5 border-b-2 font-medium transition-colors cursor-pointer"
        :class="leftTab === 'session' ? 'text-foreground border-primary' : 'text-muted-foreground border-transparent hover:text-foreground'"
        @click="leftTab = 'session'"
      >
        <MessageSquare class="h-3.5 w-3.5" />
        {{ t('run.session') }}
      </button>
      <button
        class="flex-1 flex h-10 -mb-px items-center justify-center gap-1.5 border-b-2 font-medium transition-colors cursor-pointer"
        :class="leftTab === 'files' ? 'text-foreground border-primary' : 'text-muted-foreground border-transparent hover:text-foreground'"
        @click="leftTab = 'files'"
      >
        <FolderTree class="h-3.5 w-3.5" />
        {{ t('run.files') }}
      </button>
    </div>

    <!-- Compact top toolbar: one New session button (every session is a
         conductor) and Sync, which mirrors in sessions started outside the
         app when the automatic mirror missed them and re-sorts History by
         last activity. It turns primary while a background refresh has left
         the order stale, and is there for the re-sort alone with both
         mirrors off. Row density is set in Settings › General. -->
    <div v-show="leftTab === 'session'" class="p-3 border-b border-border">
      <div class="relative flex items-center gap-1.5">
        <Button class="flex-1" :disabled="creatingSession" @click="handleNewSession">
          <Plus class="h-3.5 w-3.5" />
          {{ creatingSession ? t('run.creating') : t('run.newSession') }}
        </Button>
        <Button
          v-if="compareVisible && project"
          variant="outline"
          size="icon"
          class="h-8 w-8 rounded-sm font-normal text-muted-foreground"
          :title="t('compare.start.button')"
          :aria-label="t('compare.start.button')"
          @click="compareOpen = true"
        >
          <GitCompareArrows class="h-3.5 w-3.5" />
        </Button>
        <Button
          v-if="canSyncSessions || runsStore.orderStale"
          variant="outline"
          size="icon"
          class="h-8 w-8 rounded-sm font-normal"
          :class="runsStore.orderStale ? 'text-primary' : 'text-muted-foreground'"
          :disabled="syncingSessions"
          :title="syncTitle"
          :aria-label="syncTitle"
          @click="syncSessions"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': syncingSessions }" />
        </Button>
      </div>
    </div>

    <!-- Run history -->
    <!-- The header (search + History/Archive tabs + flag filter) is pinned:
         only the rows below it scroll, so the filter and the bulk action stay
         reachable no matter how far down the list the user is. The flag
         filter sits at the right end, shared by both tabs. -->
    <div v-show="leftTab === 'session'" class="flex-1 min-h-0 flex flex-col" data-run-history>
      <div class="shrink-0 border-b border-border">
        <div v-if="runsStore.runs.length > 0" class="px-2 pt-2.5">
          <div class="relative">
            <Search class="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-4 w-4 text-muted-foreground" />
            <Input
              v-model="sessionSearch"
              :placeholder="t('run.searchSessionsPlaceholder')"
              class="pl-8 pr-8"
            />
            <Button
              v-if="sessionSearch"
              variant="ghost"
              size="icon-xs"
              class="absolute right-1 top-1/2 -translate-y-1/2"
              :title="t('run.clearSearch')"
              :aria-label="t('run.clearSearch')"
              @click="sessionSearch = ''"
            >
              <X class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
        <div class="flex h-10 items-center gap-2 px-3 pt-2 pb-1 text-muted-foreground">
          <HistoryViewTabs />
          <div class="ml-auto flex min-w-0 justify-end">
            <HistoryFlagFilter />
          </div>
        </div>
        <!-- Rows picked with ⌘/Ctrl- or Shift-click (CA-25): act on all of them. -->
        <MultiSelectBar v-if="selectedCount > 0" />
      </div>
      <div ref="sessionListEl" class="flex-1 min-h-0 overflow-auto flex flex-col gap-0.5 px-1.5 py-0.5" @contextmenu.prevent>
        <div v-if="runsStore.loading" class="px-4 py-3 text-xs text-muted-foreground">{{ t('common.loading') }}</div>
        <div v-else-if="runsStore.runs.length === 0" class="px-4 py-6 text-center text-xs text-muted-foreground">
          {{ t('run.noSessionsYet') }}
        </div>
        <div v-else-if="filteredRuns.length === 0" class="px-4 py-6 text-center text-xs text-muted-foreground">
          {{ t('run.noMatchingSessions') }}
        </div>
        <div
          v-else
          v-for="{ run } in pagedRuns.items"
          :key="run.id"
          :data-run-id="run.id"
          class="group relative shrink-0 rounded-sm"
          @contextmenu.prevent.stop="openRowMenu(run.id, $event.clientX, $event.clientY)"
        >
          <!-- Selected indicator bar -->
          <span
            v-if="currentRunId === run.id"
            class="absolute left-0 inset-y-2 w-0.5 rounded-r-sm bg-primary"
          />
          <!-- Row layout follows uiLayout.listDensity:
               comfortable = title line + badges/timestamp block,
               compact     = title line (+ relative time) + "account · model",
               dense       = one line; the rest lives in the row tooltip.
               An unread row is tinted in the unread dot's colour; the open,
               menu'd or picked row keeps its own background. -->
          <button
            class="flex w-full gap-2 text-left px-2 py-1.5 cursor-pointer rounded-sm transition-colors group-hover:bg-accent group-focus-within:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring focus-visible:ring-inset"
            :class="[
              historyDensity === 'dense' ? 'items-center' : 'items-start',
              { 'bg-accent': currentRunId === run.id || contextMenu?.runId === run.id },
              { 'select-none bg-primary/10 ring-1 ring-inset ring-primary/40': isSelected(run.id) },
              { 'bg-info/10': unseenIds.has(run.id) && currentRunId !== run.id && contextMenu?.runId !== run.id && !isSelected(run.id) },
            ]"
            :title="historyDensity === 'dense' ? runDenseTooltip(run) : undefined"
            :aria-pressed="selectedCount > 0 ? isSelected(run.id) : undefined"
            @pointerdown="onRowPointerDown($event, run)"
            @click="onRowClickUnlessDragged($event, run.id)"
            @keydown="onRowKeydown($event, run.id)"
          >
            <!-- Status icon sits beside the text block, as the mockup's row does. -->
            <component
              :is="runIcon(run)"
              class="shrink-0"
              :class="[
                historyDensity === 'comfortable' ? 'h-4 w-4' : 'h-3.5 w-3.5',
                historyDensity === 'dense' ? '' : 'mt-0.5',
                runIconColorClass(run),
                { 'animate-spin': runIsRunning(run) },
              ]"
              :title="runStatusTitle(run)"
            />
            <div class="min-w-0 flex-1">
            <!-- Title line: badges · title · workers · markers · time -->
            <div class="flex items-center" :class="historyDensity === 'comfortable' ? 'gap-2' : 'gap-1.5'">
              <!-- Pin / protect badges grouped so they stay tightly aligned
                   when both are shown (own gap, not the row's gap). -->
              <span
                v-if="run.pinned || run.protected || isProtectedByConductor(run)"
                class="flex shrink-0 items-center gap-1"
              >
                <Pin
                  v-if="run.pinned"
                  class="h-3 w-3 text-primary"
                  :aria-label="t('run.pinned')"
                />
                <Shield
                  v-if="run.protected"
                  class="h-3 w-3 text-success"
                  :aria-label="t('run.protected')"
                />
                <Shield
                  v-else-if="isProtectedByConductor(run)"
                  class="h-3 w-3 text-success/50"
                  :aria-label="t('run.protectedByConductor')"
                  :title="t('run.protectedByConductor')"
                />
              </span>
              <!-- Issue / PR identity (the title already reads "Issue #N"), or a session
                   synced in from outside the app (tooltip only for that one, on a span:
                   WKWebView may show no tooltip from a title attribute on an <svg>). -->
              <span
                v-if="runRefTitle(run)"
                class="inline-flex shrink-0"
                role="img"
                :title="runRefTitle(run)"
                :aria-label="runRefTitle(run)"
              >
                <component
                  :is="runRefIcon(run)"
                  class="h-3 w-3 text-muted-foreground"
                />
              </span>
              <component
                :is="runRefIcon(run)"
                v-else-if="runRefIcon(run)"
                class="h-3 w-3 shrink-0 text-muted-foreground"
              />
              <span
                class="flex-1 min-w-0 truncate text-foreground leading-[1.4]"
                :class="[historyDensity === 'dense' ? 'text-xs' : 'text-sm', { 'font-semibold': unseenIds.has(run.id), 'font-medium': currentRunId === run.id && !unseenIds.has(run.id) }]"
                :title="historyDensity === 'dense' ? undefined : runLabel(run)"
              >{{ runLabel(run) }}</span>
              <!-- Dense rows have no meta line: the flag is only its dot (name in the tooltip). -->
              <span
                v-if="historyDensity === 'dense' && runFlag(run)"
                class="h-2 w-2 shrink-0 rounded-full"
                :class="swatchClass(runFlag(run)!.color)"
                :title="t('sessionFlags.row.tooltip', { name: runFlag(run)!.label })"
              />
              <!-- Worker count (its workers never get rows of their own). -->
              <span
                v-if="runWorkerCount(run) > 0"
                class="flex shrink-0 items-center gap-0.5 font-mono text-2xs text-muted-foreground"
                :title="t('conductor.workerCountShort', { n: runWorkerCount(run) })"
              >
                <Network class="h-3 w-3" />{{ runWorkerCount(run) }}
              </span>
              <!-- A member of a compare group: opens the group's Compare screen. -->
              <button
                v-if="run.compare_group_id"
                type="button"
                class="flex shrink-0 cursor-pointer items-center gap-0.5 font-mono text-2xs text-muted-foreground hover:text-foreground"
                :title="t('compare.screen.open')"
                :aria-label="t('compare.screen.chip', { n: compareGroups.get(run.compare_group_id)?.size ?? 1 })"
                @click.stop="openCompare(run.compare_group_id)"
              >
                <GitCompareArrows class="h-3 w-3" />{{ compareGroups.get(run.compare_group_id)?.size ?? 1 }}
              </button>
              <!-- Animated attention marker: this run is waiting for a
                   permission / question answer (replaces the floating toast). -->
              <span
                v-if="pendingRequest(run.id)"
                class="relative flex h-4 w-4 shrink-0 items-center justify-center text-primary"
                :title="
                  pendingRequest(run.id)?.tool_name === 'AskUserQuestion'
                    ? t('run.waitingForAnswer')
                    : t('run.waitingForPermission')
                "
              >
                <span class="absolute inset-0 animate-ping rounded-full bg-primary/30" />
                <component
                  :is="pendingRequest(run.id)?.tool_name === 'AskUserQuestion' ? MessageCircleQuestion : ShieldQuestion"
                  class="relative h-4 w-4"
                />
              </span>
              <!-- Finished while the user looked elsewhere (all densities). -->
              <HistoryUnseenDot v-if="unseenIds.has(run.id)" />
              <!-- Relative age (compact/dense). The ⋯ trigger takes the row's
                   end on hover, so the time steps aside. -->
              <span
                v-if="historyDensity !== 'comfortable'"
                class="shrink-0 min-w-[1.25rem] text-right font-mono text-2xs text-muted-foreground"
                :class="['group-hover:invisible group-focus-within:invisible', { invisible: actionsMenuRunId === run.id }]"
                :title="historyDensity === 'dense' ? undefined : runTimestampFull(runActivityAt(run))"
              >{{ runRelativeTime(runActivityAt(run)) }}</span>
            </div>
            <!-- Compact: the flag as a tinted tag, nothing else. Kept in the
                 layout but invisible for a Session without a flag so rows
                 share one height. `pr-8` keeps it clear of the hover actions (⋯). -->
            <p
              v-if="historyDensity === 'compact'"
              class="flex h-[18px] items-center pr-8 text-2xs leading-[1.4]"
              :class="{ invisible: !runFlag(run) }"
            >
              <span
                v-if="runFlag(run)"
                class="inline-flex min-w-0 max-w-full items-center gap-1 rounded-full border px-1.5"
                :class="projectTileClass(runFlag(run)!.color)"
                :title="t('sessionFlags.row.tooltip', { name: runFlag(run)!.label })"
              >
                <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="swatchClass(runFlag(run)!.color)" />
                <span class="min-w-0 truncate">{{ runFlag(run)!.label }}</span>
              </span>
            </p>
            <!-- Comfortable meta: the AI badges (account + model) on top so a
                 long model id gets the full row width, with the timestamp on
                 its own line underneath. -->
            <div
              v-else-if="historyDensity === 'comfortable'"
              class="mt-1 pr-8 text-2xs text-muted-foreground"
              :class="{ invisible: !runStarted(run) && !runFlag(run) }"
            >
              <span
                v-if="runFlag(run)"
                class="mb-1 flex items-center gap-1.5 text-foreground/80"
                :title="t('sessionFlags.row.tooltip', { name: runFlag(run)!.label })"
              >
                <span class="h-2 w-2 shrink-0 rounded-full" :class="swatchClass(runFlag(run)!.color)" />
                <span class="min-w-0 truncate">{{ runFlag(run)!.label }}</span>
              </span>
              <!-- Account badge shown alongside the model when the run has a
                   known account of its own engine; legacy/account-less runs
                   show just the model. `pr-6` keeps
                   the badges clear of the hover actions (⋯) at the row's end. -->
              <div class="flex flex-wrap items-center gap-1.5" :class="{ invisible: !runStarted(run) }">
                <span
                  v-if="runAccountLabel(run)"
                  class="shrink-0 truncate max-w-[10rem] px-1.5 py-0.5 rounded bg-primary/10 text-2xs font-medium tracking-wide text-primary"
                  :title="runAccountLabel(run)"
                >
                  {{ runAccountLabel(run) }}
                </span>
                <!-- The model this run actually runs on (falls back to engine). -->
                <span
                  class="min-w-0 max-w-full truncate px-1.5 py-0.5 rounded bg-muted/60 font-mono text-2xs tracking-wide text-muted-foreground"
                  :title="runModelLabel(run)"
                >
                  {{ runModelLabel(run) }}
                </span>
              </div>
              <span class="mt-1 flex items-center gap-1" :class="{ invisible: !runStarted(run) }" :title="`${t('run.lastActivity')}: ${runTimestampFull(runActivityAt(run))}`">
                <Clock class="h-2.5 w-2.5 shrink-0" />
                {{ runTimestamp(runActivityAt(run)) }}
              </span>
            </div>
            </div>
          </button>
          <!-- Actions: a single overflow (⋯) menu revealed on hover/focus, so
               the row's meta info stays fully visible. The trigger also stays
               put while its menu is open (actionsMenuRunId). Running sessions
               get a safe subset — delete/refetch are hidden while live. -->
          <div
            class="absolute flex items-center rounded-sm bg-accent opacity-0 pointer-events-none transition-opacity group-hover:opacity-100 group-hover:pointer-events-auto group-focus-within:opacity-100 group-focus-within:pointer-events-auto"
            :class="[
              historyDensity === 'comfortable' ? 'right-2 bottom-2'
              : historyDensity === 'compact' ? 'right-2 bottom-1'
              : 'right-2 top-1/2 -translate-y-1/2',
              { '!opacity-100 !pointer-events-auto': actionsMenuRunId === run.id },
            ]"
          >
            <DropdownMenu
              align="right"
              @update:open="(o) => (actionsMenuRunId = o ? run.id : null)"
            >
              <template #trigger>
                <Button
                  variant="ghost"
                  size="icon-xs"
                  :aria-label="t('run.moreActions')"
                  :title="t('run.moreActions')"
                >
                  <MoreHorizontal class="h-3.5 w-3.5" />
                </Button>
              </template>

              <RunActionItems v-bind="runActionProps(run)" section="actions" v-on="runActionHandlers(run)" />
              <RunActionItems v-bind="runActionProps(run)" section="delete" v-on="runActionHandlers(run)" />
            </DropdownMenu>
          </div>

          <!-- Inline rename: overlays the row title while editing. -->
          <div
            v-if="renamingRunId === run.id"
            class="absolute inset-0 z-20 flex items-center gap-2 px-3 bg-card"
            @click.stop
          >
            <Pencil class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
            <input
              :ref="setRenameInputRef"
              v-model="renameDraft"
              type="text"
              class="flex-1 min-w-0 bg-transparent text-sm font-medium leading-tight outline-none border-b border-primary/60 pb-0.5"
              :placeholder="t('run.runNamePlaceholder')"
              @keydown.enter="enterUnlessIme($event, () => commitRename(run.id))"
              @keydown.esc="!isImeKey($event) && cancelRename()"
              @blur="commitRename(run.id)"
            />
            <Button variant="ghost" size="icon-sm" :aria-label="t('run.saveName')" :title="t('common.save')" @mousedown.prevent @click.stop="commitRename(run.id)">
              <Check class="h-3.5 w-3.5" />
            </Button>
            <Button variant="ghost" size="icon-sm" :aria-label="t('run.cancelRename')" :title="t('common.cancel')" @mousedown.prevent @click.stop="cancelRename()">
              <X class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
      </div>
      <!-- Pager (UX-62): only shown once there is more than one page. -->
      <div
        v-if="pagedRuns.totalPages > 1"
        class="flex shrink-0 items-center justify-between gap-2 border-t border-border px-2 py-1"
      >
        <Button
          variant="ghost"
          size="icon-sm"
          :disabled="pagedRuns.page <= 1"
          :title="t('run.historyPrevPage')"
          :aria-label="t('run.historyPrevPage')"
          @click="goToHistoryPage(pagedRuns.page - 1)"
        >
          <ChevronLeft class="h-3.5 w-3.5" />
        </Button>
        <span class="text-2xs tabular-nums text-muted-foreground">
          {{ t('run.historyPageOf', { page: pagedRuns.page, total: pagedRuns.totalPages }) }}
        </span>
        <Button
          variant="ghost"
          size="icon-sm"
          :disabled="pagedRuns.page >= pagedRuns.totalPages"
          :title="t('run.historyNextPage')"
          :aria-label="t('run.historyNextPage')"
          @click="goToHistoryPage(pagedRuns.page + 1)"
        >
          <ChevronRight class="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>

    <!-- Right-click / Shift+F10 menu of a History row: the same items as its ⋯. -->
    <ContextMenu
      :open="!!contextMenu && !!contextMenuRun"
      :x="contextMenu?.x ?? 0"
      :y="contextMenu?.y ?? 0"
      @close="closeRowMenu"
    >
      <template v-if="contextMenuRun">
        <RunActionItems v-bind="runActionProps(contextMenuRun)" section="actions" v-on="runActionHandlers(contextMenuRun)" />
        <RunActionItems v-bind="runActionProps(contextMenuRun)" section="delete" v-on="runActionHandlers(contextMenuRun)" />
      </template>
    </ContextMenu>

    <!-- Files tab: VSCode-style lazy file tree for this project. -->
    <FileTree
      v-show="leftTab === 'files'"
      v-if="project?.path"
      :project-path="project.path"
      :active="leftTab === 'files'"
      @open-file="openTreeFile"
    />

    <CompareStartDialog v-if="project" :open="compareOpen" :project-id="project.id" @close="compareOpen = false" />
    <SessionDragGhost />
  </div>
</template>
