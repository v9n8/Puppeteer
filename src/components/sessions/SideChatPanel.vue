<script setup lang="ts">
// The side chat panel (TU-09), right of the session: a hidden fork of it to ask
// something quick without adding to the session. Its turns render like the
// session's (StreamLog). Quote, under each answer or on a selection, puts a
// quote card in this side chat's composer; Quote to main session (SE-50), in the
// main session's composer.
// One side chat per tab (SideChatTabs); this shows the active one. State lives
// in useSideChat; the composer at the bottom is SideChatComposer.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { AlertTriangle, Hourglass } from 'lucide-vue-next'
import StreamLog from '@/components/StreamLog.vue'
import { Button, Spinner } from '@/components/ui'
import ListPaneResizer from '@/components/listDetail/ListPaneResizer.vue'
import { useSelectionSurface } from '@/composables/useSelectionSurface'
import { focusIfLost } from '@/lib/focusReturn'
import { SIDE_CHAT_TAB_PANEL_ID, sideChatHideReturnsFocus, sideChatTabId } from '@/lib/sideChat'
import { sideChatTabDraftKey } from '@/lib/sideChatComposer'
import { IS_SIDE_CHAT_WINDOW } from '@/lib/windowMode'
import SideChatComposer from './SideChatComposer.vue'
import SideChatTabs from './SideChatTabs.vue'
import { useRunPanes } from './useRunPanes'
import { useRunSession } from './useRunSession'
import { useSideChat } from './useSideChat'
import { useSideChatFollow } from './useSideChatFollow'
import { useSideChatSentQuotes } from './useSideChatSentQuotes'

const { t } = useI18n()
const { openLink } = useOpenExternal()
// `fill`: its own window (SE-41), the panel takes the whole width.
const props = defineProps<{ fill?: boolean }>()
const { renderText, fileMatcher, fileExists, pathChecker, fileListVersion, openFile, project, composerEl } = useRunSession()
const { state, tab, side, sideTurnNow, entries, contextLost, bringBack, quoteHere, quoteReveal, show } = useSideChat()
// Beside the session its width is the user's, dragged on its left edge.
const panes = useRunPanes()
// Sent messages' quote cards: the side log works out their links itself (the rows' offsets are the side log's).
const { quoteSets, followSentQuote } = useSideChatSentQuotes()

const panelEl = ref<HTMLElement | null>(null)
const logEl = ref<HTMLElement | null>(null)
// The active tab's draft: one composer per tab (keyed by the tab), so switching
// tabs remounts it on that tab's draft; its key follows the tab's side chat once made.
const draftKey = computed(() => (tab.value ? sideChatTabDraftKey(tab.value) : ''))

// Its own selection surface, with two Quote targets: this side chat, and the main session.
useSelectionSurface({
  el: logEl,
  allow: { quote: true, quoteMain: true, translate: true, copyMd: true },
  runId: () => side.value?.id ?? null,
  quoteTarget: () => (side.value ? { label: t('run.sideChat.title'), append: quoteHere } : null),
  quoteMainTarget: () => (side.value ? { label: t('run.sideChat.mainSession'), append: bringBack } : null),
})

function onOpenUrl(url: string) {
  openLink(url, 'sideChat.openLink')
}

// Hiding the panel (X, or its last tab closed or kept) unmounts the control that
// had focus, dropping it to <body>: hand it to the main composer (SE-44). Checked
// before the render that removes the panel. A session change swaps the state: left alone.
watch(() => [state.value, state.value?.visible] as const, ([st, visible], [prev, was]) => {
  if (st !== prev || !was || visible) return
  if (!sideChatHideReturnsFocus(document.activeElement, document.body, panelEl.value, IS_SIDE_CHAT_WINDOW)) return
  focusIfLost(() => composerEl.value)
}, { flush: 'pre' })

// Follow the answer while it streams, unless the reader left the bottom.
const { onLogScroll } = useSideChatFollow(logEl, () => tab.value?.key, () => entries.value, quoteReveal)
</script>

<template>
  <aside v-if="state?.visible" ref="panelEl" class="flex flex-col border-border bg-card" :class="props.fill ? 'w-full flex-1' : 'relative shrink-0 border-l'" :style="props.fill ? undefined : { width: `${panes.chat.width.value}px` }" :aria-label="t('run.sideChat.title')" data-side-chat-drop>
    <SideChatTabs />

    <!-- Fixed above the log, so it stays in view while the turns scroll. -->
    <p v-if="contextLost" role="status" class="flex shrink-0 gap-1.5 border-b border-border px-3 py-1.5 text-xs text-warning">
      <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0" />{{ t('run.sideChat.noConversation') }}
    </p>

    <div
      :id="SIDE_CHAT_TAB_PANEL_ID"
      ref="logEl"
      role="tabpanel"
      :aria-labelledby="state?.activeKey ? sideChatTabId(state.activeKey) : undefined"
      class="min-h-0 flex-1 overflow-y-auto px-2 py-2"
      @scroll.passive="onLogScroll"
    >
      <p v-if="tab?.phase === 'wait' || tab?.held" class="flex items-center gap-1.5 px-1 py-2 text-xs text-muted-foreground">
        <Hourglass class="h-3.5 w-3.5 shrink-0" />{{ t('run.sideChat.waiting') }}
      </p>
      <p v-else-if="tab?.phase === 'opening'" class="flex items-center gap-1.5 px-1 py-2 text-xs text-muted-foreground">
        <Spinner size="xs" class="shrink-0" />{{ t('run.sideChat.opening') }}
      </p>
      <!-- Retry goes through show(), whose open step retries a failed open (sideChatOpenStep). -->
      <div v-else-if="tab?.phase === 'error'" role="alert" class="flex flex-wrap items-center gap-2 px-1 py-2 text-xs">
        <span class="text-destructive">{{ tab.error }}</span>
        <Button variant="outline" size="xs" @click="show()">{{ t('common.retry') }}</Button>
      </div>
      <p v-else-if="!entries.length" class="px-1 py-2 text-xs text-muted-foreground">{{ t('run.sideChat.empty') }}</p>
      <StreamLog
        v-if="side && entries.length"
        :entries="entries"
        :run-id="side.id"
        :running="sideTurnNow === 'turn'"
        :render-text="renderText"
        :file-matcher="fileMatcher"
        :file-exists="fileExists"
        :file-list-version="fileListVersion"
        :path-checker="pathChecker"
        :project-path="project?.path"
        :quote-reveal="quoteReveal"
        :quote-sets="quoteSets"
        group-steps
        @open-file="openFile"
        @open-url="onOpenUrl"
        @quote-jump="followSentQuote"
      />
    </div>

    <SideChatComposer v-if="tab" :key="tab.key" :draft-key="draftKey" />
    <ListPaneResizer
      v-if="!props.fill"
      edge="left"
      :label="t('run.sideChat.resize')"
      :width="panes.chat.width.value"
      :min="panes.chat.min"
      :max="panes.chat.max.value"
      @drag="panes.chat.drag"
      @commit="panes.chat.commit"
      @reset="panes.chat.reset"
    />
  </aside>
</template>
