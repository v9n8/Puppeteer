<script setup lang="ts">
// The run screen: left rail, then the session column (header, tab bar, AI result
// pane or a file tab, composer, info bar) and conductor sidebar. Each part lives in components/sessions and shares
// this view's state through createRunSession / useRunSession (UX-03).
import RewindDialog from '@/components/sessions/RewindDialog.vue'
import RunHeader from '@/components/sessions/RunHeader.vue'
import ArchivedSessionBanner from '@/components/sessions/ArchivedSessionBanner.vue'
import RunSessionRail from '@/components/sessions/RunSessionRail.vue'
import RunLogPane from '@/components/sessions/RunLogPane.vue'
import SessionTabBar from '@/components/sessions/SessionTabBar.vue'
import SessionSplitView from '@/components/sessions/SessionSplitView.vue'
import FileTabView from '@/components/sessions/FileTabView.vue'
import ChangedFilesTab from '@/components/sessions/ChangedFilesTab.vue'
import RunComposer from '@/components/sessions/RunComposer.vue'
import TurnStatusBar from '@/components/sessions/TurnStatusBar.vue'
import RunWorkerSidebar from '@/components/sessions/RunWorkerSidebar.vue'
import SideChatPanel from '@/components/sessions/SideChatPanel.vue'
import RunStatusBar from '@/components/sessions/RunStatusBar.vue'
import ErrorBoundary from '@/components/ErrorBoundary.vue'
import ListPaneResizer from '@/components/listDetail/ListPaneResizer.vue'
import { computed, ref, type ComponentPublicInstance } from 'vue'
import { useI18n } from 'vue-i18n'
import { createRunSession } from '@/components/sessions/useRunSession'
import { provideRunPanes } from '@/components/sessions/useRunPanes'
import { provideSideChat } from '@/components/sessions/useSideChat'
import { IS_SIDE_CHAT_WINDOW } from '@/lib/windowMode'
import { effectiveLayout, fileAreaTab, SPLIT_MIN_WINDOW } from '@/lib/sessionTabs'
import { useSessionTabsStore } from '@/stores/sessionTabs'

const session = createRunSession()
const {
  uiLayout, isSessionWindow, composerVisible, agentsPlace, rewindTarget, onRewound, closeRewind, currentRunId,
} = session
// The side chat beside the session (TU-09): its panel and the header's button.
const sideChat = provideSideChat(session)

const { t } = useI18n()
// The session list and the side chat are dragged wider or narrower; both give way
// so the conversation keeps its minimum. The row is measured without the nav
// sidebar; the agents panel takes its own width out of it.
const rowEl = ref<HTMLElement | null>(null)
const workerEl = ref<ComponentPublicInstance | null>(null)
const panes = provideRunPanes({
  rowEl,
  workerEl,
  listShown: () => !isSessionWindow,
  // What SideChatPanel draws here: not `shown`, which also covers its own window.
  chatShown: () => !isSessionWindow && !!sideChat.state.value?.visible,
})

// A file tab (V3-24) or the Changed files tab (V3-26) of this Session is selected:
// it takes the conversation's place; in the split view (V3-27) it is the right
// side's tab and the conversation stays on the left.
const sessionTabs = useSessionTabsStore()
const tabsState = computed(() => sessionTabs.stateFor(currentRunId.value ?? ''))
const layout = computed(() => effectiveLayout(tabsState.value, uiLayout.windowWidth))
const isSplit = computed(() => layout.value === 'split')
const narrowNotice = computed(() => !!tabsState.value.split?.on && tabsState.value.tabs.length > 0 && uiLayout.windowWidth < SPLIT_MIN_WINDOW)
const activeTab = computed(() => fileAreaTab(tabsState.value, layout.value))
const showingFile = computed(() => activeTab.value.startsWith('file:'))
const showingChanged = computed(() => activeTab.value === 'changed')

function onSplitCommit(leftPx: number, totalPx: number) {
  if (currentRunId.value) sessionTabs.setRatio(currentRunId.value, leftPx, totalPx)
}
function onSplitReset() {
  if (currentRunId.value) sessionTabs.resetRatio(currentRunId.value)
}
// Mounted while the tab exists, so its count stays right and it follows the Session.
const hasChangedTab = computed(() => !!currentRunId.value && sessionTabs.stateFor(currentRunId.value).tabs.some((t) => t.id === 'changed'))
</script>

<template>
  <!-- The run's side chat window (SE-41) / agents window (UX-119): that panel and nothing else. -->
  <div v-if="IS_SIDE_CHAT_WINDOW" class="flex h-full overflow-hidden"><SideChatPanel fill /></div>
  <div v-else-if="agentsPlace === 'window'" class="flex h-full overflow-hidden">
    <RunWorkerSidebar detached />
  </div>
  <div v-else class="flex flex-col h-full">
    <div ref="rowEl" class="flex flex-1 overflow-hidden">
      <!-- Left panel: controls + history (hidden in a session pop-out — that
           window is locked to its one run, no switcher). The handle
           sits in a wrapper: the rail clips its overflow, which would cut it in half. -->
      <div v-if="!isSessionWindow" class="relative flex shrink-0">
        <RunSessionRail />
        <ListPaneResizer
          :label="t('run.resizeSessionList')"
          :width="panes.list.width.value"
          :min="panes.list.min"
          :max="panes.list.max.value"
          @drag="panes.list.drag"
          @commit="panes.list.commit"
          @reset="panes.list.reset"
        />
      </div>

      <!-- Terminal panel (split-pane: Content | AI Result) -->
      <div class="flex-1 flex flex-col overflow-hidden bg-background">
        <!-- Header: this session's name, bookmarks, the Conversation tools, find; as wide as the session column. -->
        <RunHeader />
        <ArchivedSessionBanner />
        <!-- One frame for both layouts (V3-27): the parts only change grid cell, so the
             conversation keeps its scroll and its stream when the Session is split or not,
             or a file is read (hidden, never unmounted). -->
        <SessionSplitView
          :split="isSplit"
          :ratio="tabsState.split?.ratio ?? 0.5"
          :narrow-notice="narrowNotice"
          :show-log="!showingFile && !showingChanged"
          :show-file="showingFile || showingChanged"
          @commit="onSplitCommit"
          @reset="onSplitReset"
        >
          <template #tabbar><SessionTabBar v-if="currentRunId" :group="isSplit ? 'left' : 'all'" /></template>
          <template #rtabbar><SessionTabBar v-if="currentRunId && isSplit" group="right" /></template>
          <!-- Error boundaries (per pane): a render error in the conversation or the
               Changed files tab shows a card there only; the tab bars, composer and
               info bar stay usable. File tabs have one each (FileTabView). -->
          <template #log>
            <ErrorBoundary name="log" :reset-key="currentRunId ?? ''"><RunLogPane /></ErrorBoundary>
          </template>
          <template #file>
            <FileTabView v-if="currentRunId" v-show="showingFile" :active-id="activeTab" />
            <!-- A wrapper for v-show: the boundary renders a fragment, which v-show cannot hide. -->
            <div v-if="hasChangedTab" v-show="showingChanged" class="flex min-h-0 flex-1 flex-col">
              <ErrorBoundary name="changed" :reset-key="currentRunId ?? ''"><ChangedFilesTab /></ErrorBoundary>
            </div>
          </template>
          <!-- Turn status bar (V3-17): what the last turn is doing; opens its steps and todo. -->
          <template #status><TurnStatusBar v-if="composerVisible" /></template>
          <!-- Composer: prompt input on top, run controls in the footer below -->
          <template #composer><RunComposer v-if="composerVisible" /></template>
          <!-- Info bar: usage, context, connections, links. Shown with the composer. -->
          <template #info><RunStatusBar v-if="composerVisible" /></template>
        </SessionSplitView>
      </div>

      <!-- Agents panel: only once the session has a worker or the open run a
           sub-agent, so a session without either keeps the full width. It lists
           the workers (tree + control-plane timeline) and the sub-agents,
           collapsible to a thin rail; while it has its own window, a stand-in
           that brings that window forward (UX-120). -->
      <RunWorkerSidebar v-if="agentsPlace === 'side' || agentsPlace === 'away'" ref="workerEl" :away="agentsPlace === 'away'" />
      <!-- Side chat (TU-09): only while the session has one open. -->
      <SideChatPanel v-if="!isSessionWindow" />
    </div>

    <RewindDialog
      :run-id="rewindTarget?.runId ?? null"
      :turn="rewindTarget?.turn ?? null"
      @close="closeRewind"
      @done="(outcome) => onRewound(outcome)"
    />
  </div>
</template>

<!-- Markdown output styling is global (src/assets/main.css): the streaming AI
     result is rendered via v-html inside <StreamLog>, which scoped :deep() rules
     here cannot reach. -->
