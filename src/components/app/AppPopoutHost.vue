<script setup lang="ts">
// Every window that is not the main one: the bare pop-outs (file viewer,
// permission prompt, new note, Notes, Slack, PR Inbox,
// Calendar, Settings, Stats) and the session pop-out. App.vue
// renders this instead of the main window's chrome.
import { computed, defineAsyncComponent } from 'vue'
import { RouterView, useRoute } from 'vue-router'
import { useI18n } from 'vue-i18n'
import { PowerOff } from 'lucide-vue-next'
import { useFeaturesStore } from '@/stores/features'
import { ConfirmModal, PromptModal, ToastHost } from '@/components/ui'
import ImageCompareHost from '@/components/ImageCompareHost.vue'
import ErrorBoundary from '@/components/ErrorBoundary.vue'
import WindowsOverlay from '@/components/windows/WindowsOverlay.vue'
import { popoutFeature } from '@/lib/featureGate'
import {
  IS_CALENDAR_WINDOW as isCalendarWindow,
  IS_FILE_WINDOW as isFileWindow,
  IS_ITEM_WINDOW as isItemWindow,
  IS_PERMISSION_WINDOW as isPermissionWindow,
  IS_PR_INBOX_WINDOW as isPrInboxWindow,
  IS_SECRET_NOTES_WINDOW as isSecretNotesWindow,
  IS_SESSION_WINDOW as isSessionWindow,
  IS_SETTINGS_WINDOW as isSettingsWindow,
  IS_SLACK_WINDOW as isSlackWindow,
  IS_STATS_WINDOW as isStatsWindow,
} from '@/lib/windowMode'

// Each pop-out loads only its own view (a chunk of its own). A chunk that
// fails to load reaches the view's ErrorBoundary like a render error.
const FileViewerWindow = defineAsyncComponent(() => import('@/views/FileViewerWindow.vue'))
const PermissionWindow = defineAsyncComponent(() => import('@/views/PermissionWindow.vue'))
const ItemWindow = defineAsyncComponent(() => import('@/views/ItemWindow.vue'))
const SecretNotesWindow = defineAsyncComponent(() => import('@/views/SecretNotesWindow.vue'))
const SlackThreadsWindow = defineAsyncComponent(() => import('@/views/SlackThreadsWindow.vue'))
const PrInboxWindow = defineAsyncComponent(() => import('@/views/PrInboxWindow.vue'))
const CalendarWindow = defineAsyncComponent(() => import('@/views/CalendarWindow.vue'))
const SettingsWindow = defineAsyncComponent(() => import('@/views/SettingsWindow.vue'))
const StatsWindow = defineAsyncComponent(() => import('@/views/StatsWindow.vue'))


// The feature a gated pop-out (PR Inbox, Notes, …) belongs to, if this is one.
const gatedPopout = popoutFeature(window.location.search)

const features = useFeaturesStore()
const gatedPopoutOn = computed(() => !!gatedPopout && features.loaded && features.isOn(gatedPopout))
const { t } = useI18n()
const route = useRoute()
</script>

<template>
  <!-- A gated pop-out whose feature is off (or, blank, not loaded yet): a notice
       instead of the window, so one left open when the switch flipped stops. -->
  <div
    v-if="gatedPopout && !gatedPopoutOn"
    class="app-shell flex h-screen w-screen items-center justify-center bg-background p-6 text-foreground"
  >
    <div v-if="features.loaded" class="flex max-w-sm flex-col items-center gap-3 text-center">
      <div class="flex h-12 w-12 items-center justify-center rounded-xl bg-muted">
        <PowerOff class="h-6 w-6 text-muted-foreground" />
      </div>
      <p class="text-sm font-semibold">{{ t('features.disabled.title') }}</p>
      <p class="text-xs text-muted-foreground">{{ t('features.disabled.body') }}</p>
    </div>
  </div>

  <!-- Each pop-out view sits in an error boundary: a render error shows a card
       instead of a blank window. -->
  <!-- Pop-out file viewer window: bare layout, no app chrome. -->
  <ErrorBoundary v-else-if="isFileWindow" name="popout"><FileViewerWindow /></ErrorBoundary>

  <!-- Pop-out permission prompt window: bare layout, mirrors the main window. -->
  <ErrorBoundary v-else-if="isPermissionWindow" name="popout"><PermissionWindow /></ErrorBoundary>

  <!-- THE new-note window: the capture window notes are written in. -->
  <ErrorBoundary v-else-if="isItemWindow" name="popout"><ItemWindow /></ErrorBoundary>

  <!-- THE Notes window: regular notes and the password-sealed vault (local only). -->
  <ErrorBoundary v-else-if="isSecretNotesWindow" name="popout"><SecretNotesWindow /></ErrorBoundary>

  <!-- THE Slack threads window: Slack-like reader of the fetched + translated threads. -->
  <ErrorBoundary v-else-if="isSlackWindow" name="popout"><SlackThreadsWindow /></ErrorBoundary>

  <!-- THE PR Inbox window: the PR Inbox screen on its own OS window. -->
  <ErrorBoundary v-else-if="isPrInboxWindow" name="popout"><PrInboxWindow /></ErrorBoundary>

  <!-- THE Calendar window: the Calendar screen on its own OS window. -->
  <ErrorBoundary v-else-if="isCalendarWindow" name="popout"><CalendarWindow /></ErrorBoundary>

  <!-- THE Settings window: the Settings screen on its own OS window (when the user moved it there). -->
  <ErrorBoundary v-else-if="isSettingsWindow" name="popout"><SettingsWindow /></ErrorBoundary>

  <!-- THE Stats window: the Stats screen on its own OS window (when the user moved it there). -->
  <ErrorBoundary v-else-if="isStatsWindow" name="popout"><StatsWindow /></ErrorBoundary>

  <!-- Session pop-out: one run in its own OS window. Reuses the full RunView via
       the router, but with no sidebar / nav / docks / app-wide notifiers — just
       the conversation, its toolbar and composer. -->
  <div
    v-else-if="isSessionWindow"
    class="app-shell flex flex-col h-screen bg-background text-foreground overflow-hidden"
  >
    <main class="flex-1 min-w-0 flex flex-col overflow-hidden">
      <div class="flex-1 min-w-0 overflow-auto">
        <ErrorBoundary name="popout" :reset-key="route.fullPath">
          <RouterView />
        </ErrorBoundary>
      </div>
    </main>
    <!-- Overlay hosts the run screen relies on; NOT PermissionNotifier /
         CalendarReminder — those stay owned by the main window. Settings opens
         in the main window or its own, never here (router settingsGuard). -->
    <ConfirmModal />
    <PromptModal />
    <ToastHost />
    <ImageCompareHost />
  </div>

  <!-- "Open windows" over whichever window has the focus (⌘⇧E); not over the
       transient permission prompt. -->
  <WindowsOverlay v-if="!isPermissionWindow" />
</template>
