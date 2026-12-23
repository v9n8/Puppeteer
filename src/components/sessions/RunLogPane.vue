<script setup lang="ts">
// The run screen's main pane: the issue/PR Content column and the AI result
// (⌘F bar, history log or live output, jump buttons). State lives in useRunSession.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import {
  Terminal, FileText, MessageSquare, ChevronDown, ChevronUp,
  ChevronsUp, ChevronsDown, MessagesSquare,
} from 'lucide-vue-next'
import FindBar from '@/components/FindBar.vue'
import StreamLog from '@/components/StreamLog.vue'
import TurnCutMark from './TurnCutMark.vue'
import TurnMinimap from './TurnMinimap.vue'
import PromptSuggestionChip from './PromptSuggestionChip.vue'
import InlinePermissionBlock from '@/components/permission/InlinePermissionBlock.vue'
import { DropdownMenu, DropdownItem, DropdownLabel, Spinner } from '@/components/ui'
import { turnCounterLabel } from '@/lib/turnPosition'
import { fallbackLastTurnCut } from '@/lib/turnCut'
import { shownSuggestion } from '@/lib/promptSuggestion'
import { vMermaid } from '@/lib/mermaid'
import { vCopyCode } from '@/lib/copyCode'
import { hrefFileRef, parseLineRef, decorateFileLinks } from '@/lib/fileLinks'
import { turnAtOffset } from '@/lib/turnPosition'
import { useRunSession } from './useRunSession'
import { useZenMode } from './useZenMode'
import { useSideChatIfProvided } from './useSideChat'
import RunStatusAnnouncer from './RunStatusAnnouncer.vue'
import { useUILayoutStore } from '@/stores/uiLayout'

const { t } = useI18n()
const {
  currentRunId, currentRun, currentIsSession, liveEntries, liveHasStream, currentStatus,
  outputEl, historyEl, historyEntries, historyHasStream, historyLoading, HISTORY_PAGE_STEP,
  historyHasMore, historyLoadingMore, historyHasMoreBelow, showEarlierHistory, showLaterHistory,
  inputContent, inputContentError, inputContentLoading, renderText, isViewingHistory,
  hasLiveOutput, splitContainerEl, isResizing, resultSplitEl,
  contentVisible, showResizeHandle, noSession, contentWidth, resultWidth,
  startResize, liveLegacyHtml, historyLegacyHtml, stickToBottom, scrollOutputToBottom,
  onOutputScroll, navTurns, showTurnNav, activeTurnSeq, onTurnMenuToggle, turnPositionTracked,
  currentTurnSeq, turnAwayFromTop, scrollToFirstTurn, jumpToSessionTurn, prevTurn, nextTurn,
  onOutputPointerDown, historyAwayFromBottom, scrollHistoryToLatest, onHistoryScroll,
  runFind, findOpen, logHits, logHitsTruncated, logSearching, logSearchActive,
  jumpToLogHit, jumpToLiveHit, fileMatcher, fileExists, pathChecker, fileListVersion, openFile, quoteSets, quoteReveal, agentCardJump, showSubagent, agentsDetached,
  jumpToQuote, session, project, liveHasMore, liveLoadingMore, showEarlierLive, insertCaptureRef,
} = useRunSession()
const sideChat = useSideChatIfProvided()
// Which prompt (Lượt n) each hit of the whole log sits in.
const logHitTurns = computed(() => {
  const offsets = navTurns.value.map((turn) => turn.offset)
  return logHits.value.map((hit) => turnAtOffset(offsets, hit.offset))
})
const uiLayout = useUILayoutStore()
const { historyZenHidden, liveZenHidden, zenFindCount } = useZenMode()
// A log from before the marks existed: its last turn's cut comes from the run's own record.
const historyFallbackCut = computed(() =>
  historyHasMoreBelow.value ? null : fallbackLastTurnCut(historyEntries.value, currentRun.value),
)
const liveFallbackCut = computed(() => fallbackLastTurnCut(liveEntries.value, currentRun.value))
// The SDK's suggested next prompt (UX-104), under the last turn only.
const historySuggestion = computed(() => (historyHasMoreBelow.value || historyFallbackCut.value ? null : shownSuggestion(historyEntries.value)))
const liveSuggestion = computed(() => (liveHasStream.value && !liveFallbackCut.value ? shownSuggestion(liveEntries.value) : null))

// Floating column (E8): round 32px buttons, icons only.
const NAV_BTN =
  'flex h-6 w-6 items-center justify-center rounded-full text-foreground/70 transition-colors hover:bg-accent/60 hover:text-foreground cursor-pointer'
const JUMP_BTN =
  'pointer-events-auto flex h-8 w-8 items-center justify-center rounded-full border border-border bg-card text-foreground/80 shadow-md transition-[opacity,color] hover:text-foreground cursor-pointer'
const JUMP_OFF = 'pointer-events-none opacity-0'
// Open look of the Side chat button; bg-card stays so the log never shows through it.
const JUMP_ON = '!border-primary/50 !text-primary'
// "Top" once the reader has left the start of the log; "Latest" once they have
// scrolled up away from the bottom (live), or the history window is not at its end.
const canJumpTop = computed(() => turnPositionTracked.value && turnAwayFromTop.value)
const canJumpLatest = computed(() =>
  isViewingHistory.value
    ? historyHasStream.value && !historyLoading.value && (historyAwayFromBottom.value || historyHasMoreBelow.value)
    : hasLiveOutput.value && !stickToBottom.value,
)
function jumpToLatest() {
  if (isViewingHistory.value) {
    scrollHistoryToLatest()
  } else {
    stickToBottom.value = true
    scrollOutputToBottom()
  }
}

// Directive for RunView's own markdown containers (issue/PR Content, legacy
// HTML). Marks inline `<code>` that names a project file as a clickable link.
const vFileLinks = {
  mounted: (el: HTMLElement) => decorateFileLinks(el, fileMatcher),
  updated: (el: HTMLElement) => decorateFileLinks(el, fileMatcher),
}
function onProseClick(e: MouseEvent) {
  const target = e.target as HTMLElement
  const code = target.closest('code.file-link') as HTMLElement | null
  const path = code?.getAttribute('data-file-path')
  if (path) { e.preventDefault(); openFile(path, parseLineRef(code?.textContent ?? '')); return }
  // Markdown link: prevent the webview from navigating (relative hrefs blank
  // the SPA). Open project files in the viewer, external URLs in the browser.
  const anchor = target.closest('a') as HTMLAnchorElement | null
  if (anchor) {
    e.preventDefault()
    const href = anchor.getAttribute('href') ?? ''
    if (!href) return
    if (/^(https?:|mailto:)/i.test(href)) { onOpenUrl(href); return }
    const ref = hrefFileRef(href)
    if (!ref) return
    const fp = fileMatcher(ref.path)
    if (fp) { openFile(fp, ref.line); return }
    // Not in the project list: open it only when it is a real file.
    void fileExists(ref.path).then((ok) => { if (ok) openFile(ref.path, ref.line) })
  }
}

function onOpenUrl(url: string) {
  openUrl(url).catch(() => { /* opener unavailable */ })
}
</script>

<template>
  <!-- No sessions yet: hide the Content / AI Result panels entirely and
       show a single centered empty state. -->
  <div v-if="noSession" class="flex-1 flex items-center justify-center p-6">
    <div class="text-center max-w-xs">
      <MessageSquare class="h-10 w-10 text-foreground/20 mx-auto mb-4" />
      <p class="text-sm font-medium text-foreground/70">{{ t('run.noSessionsYet') }}</p>
    </div>
  </div>

  <!-- Split container -->
  <div
    v-else
    ref="splitContainerEl"
    class="flex-1 flex overflow-hidden min-h-0"
  >
    <!-- Content column (hidden for sessions or when toggled off) -->
    <div
      v-if="contentVisible"
      class="flex flex-col overflow-hidden bg-background min-w-0 min-h-0"
      :style="{ width: contentWidth }"
    >
      <!-- h-8: same row height as the rail tab bar and the AI Result
           header, so all three border lines meet up. -->
      <div class="flex items-center gap-2 px-3 h-8 bg-card border-b border-border shrink-0">
        <FileText class="h-3.5 w-3.5 text-foreground/40" />
        <span class="text-2xs font-mono text-foreground/60">{{ t('run.content') }}</span>
      </div>
      <div class="flex-1 min-h-0 overflow-auto p-4">
        <template v-if="!currentRunId">
          <div class="flex items-center justify-center h-full">
            <div class="text-center">
              <FileText class="h-8 w-8 text-foreground/20 mx-auto mb-3" />
              <p class="text-xs text-foreground/30 font-mono">{{ t('run.fetchToBegin') }}</p>
            </div>
          </div>
        </template>
        <template v-else-if="inputContentLoading">
          <div class="flex items-center gap-2 text-xs text-muted-foreground">
            <Spinner class="text-primary" size="sm" />
            <span>{{ t('run.loadingContent') }}</span>
          </div>
        </template>
        <template v-else-if="inputContentError">
          <div class="text-xs text-destructive">
            <p class="font-medium mb-1">{{ t('run.couldNotLoadContent') }}</p>
            <p class="text-foreground/60">{{ inputContentError }}</p>
          </div>
        </template>
        <template v-else-if="inputContent">
          <div
            v-file-links
            v-mermaid
            v-copy-code
            v-html="renderText(inputContent)"
            class="markdown-output text-sm leading-relaxed text-foreground"
            @click="onProseClick"
          />
        </template>
        <template v-else>
          <p class="text-xs text-foreground/40">{{ t('run.noContentAvailable') }}</p>
        </template>
      </div>
    </div>

    <!-- Resize handle (only when both panels are visible) -->
    <div
      v-if="showResizeHandle"
      class="group relative shrink-0 w-px bg-border cursor-col-resize select-none"
      :class="{ 'bg-primary/60': isResizing }"
      @mousedown="startResize"
    >
      <!-- Wider hover hit area for easier grabbing. Extends only to the
           right so it never overlaps the Content column's scrollbar. -->
      <div
        class="absolute inset-y-0 left-0 -right-2.5 z-10 transition-colors group-hover:bg-primary/30"
        :class="{ 'bg-primary/40': isResizing }"
      />
    </div>

    <!-- AI Result column (always shown; full width when Content is hidden) -->
    <div
      ref="resultSplitEl"
      class="relative flex overflow-hidden bg-background min-w-0 min-h-0"
      :style="{ width: resultWidth }"
    >
      <!-- AI result main content (left; always flex-1 so it fills the
           space the moment the question panel appears/disappears — no
           intermediate frame where the column is stuck at a fixed width). -->
      <div class="relative flex-1 flex flex-col overflow-hidden min-w-0 min-h-0">
      <!-- ⌘F bar floats over the top-right of the log (like the Slack thread);
           the hits of the whole log hang under it (history pane, or a live
           pane with older records not loaded). -->
      <div v-if="findOpen" class="absolute top-2 right-4 z-20 flex w-fit max-w-[calc(100%-2rem)] flex-col gap-2">
        <FindBar :find="runFind" />
        <!-- Zen mode shows the hidden steps holding the query; say so, so a match is never silently missing. -->
        <div
          v-if="zenFindCount"
          role="status"
          class="flex items-center gap-2 self-end rounded-md border border-border bg-card px-2.5 py-1.5 text-2xs text-foreground/70 shadow-lg shadow-black/30"
        >
          <span>{{ t('streamLog.zen.hiddenMatches', { n: zenFindCount }, zenFindCount) }}</span>
          <button type="button" class="font-medium text-primary hover:underline cursor-pointer" @click="uiLayout.toggleZen()">
            {{ t('streamLog.zen.showAll') }}
          </button>
        </div>
        <div v-if="logSearchActive" class="w-0 min-w-full rounded-md border border-border bg-card text-xs shadow-lg shadow-black/30">
          <div
            v-if="logSearching || !logHits.length"
            class="px-2.5 py-1.5 text-2xs text-foreground/50"
          >
            <template v-if="logSearching">{{ t('find.searchingSession') }}</template>
            <template v-else>{{ t('find.noSessionMatches') }}</template>
          </div>
          <div v-else class="max-h-64 overflow-y-auto py-1">
            <button
              v-for="(hit, i) in logHits"
              :key="hit.offset"
              type="button"
              class="w-full px-2.5 py-1 text-left text-foreground/80 break-words line-clamp-2 transition-colors hover:bg-accent/60 hover:text-foreground cursor-pointer"
              @click="isViewingHistory ? jumpToLogHit(hit) : jumpToLiveHit(hit)"
            >
              <span v-if="logHitTurns[i] !== null" class="mr-1.5 font-medium text-foreground/50">{{ t('find.sessionHitTurn', { n: logHitTurns[i] }) }} ·</span>{{ hit.snippet }}
            </button>
            <div v-if="logHitsTruncated" class="px-2.5 py-1 text-2xs text-foreground/50">
              {{ t('find.sessionHitsTruncated', { n: logHits.length }) }}
            </div>
          </div>
        </div>
      </div>

      <!-- Log viewer (selected history run) -->
      <div
        v-if="isViewingHistory"
        ref="historyEl"
        class="chat-text flex-1 min-h-0 overflow-auto pl-6 pr-14 py-5 text-md leading-[1.6]"
        @scroll="onHistoryScroll"
      >
        <!-- Loading animation while the log is read + parsed from disk. -->
        <div
          v-if="historyLoading"
          class="flex h-full flex-col items-center justify-center gap-3 text-muted-foreground"
        >
          <Spinner class="text-primary" size="lg" />
          <span class="text-xs">{{ t('run.loadingLog') }}</span>
        </div>
        <template v-else-if="historyHasStream">
          <!-- Fetch the next window of older records on demand. Opening a
               run only reads its tail, so the first paint stays fast no
               matter how long the conversation got. -->
          <div v-if="historyHasMore" class="search-skip mb-3 flex justify-center">
            <button
              type="button"
              class="rounded-full border border-border bg-muted/60 px-3 py-1 text-2xs text-foreground/70 hover:bg-accent/60 transition-colors cursor-pointer disabled:opacity-50"
              :disabled="historyLoadingMore"
              @click="showEarlierHistory"
            >
              {{ historyLoadingMore ? t('common.loading') : t('run.showEarlier', { count: HISTORY_PAGE_STEP }) }}
            </button>
          </div>
          <StreamLog
            :entries="historyEntries"
            :run-id="currentRunId"
            :running="false"
            :render-text="renderText"
            :file-matcher="fileMatcher"
            :file-exists="fileExists"
            :file-list-version="fileListVersion"
            :path-checker="pathChecker"
            :project-path="project?.path"
            :group-steps="!uiLayout.zen"
            :zen-hidden="historyZenHidden"
            :steps-command="uiLayout.stepsCommand"
            :find-query="findOpen ? runFind.query.value : ''"
            :find-case-sensitive="runFind.caseSensitive.value"
            :quote-sets="quoteSets"
            :quote-reveal="quoteReveal"
            :agent-card-jump="agentCardJump"
            :open-subagent="agentsDetached ? undefined : showSubagent"
            @open-file="openFile"
            @open-url="onOpenUrl"
            @quote-jump="jumpToQuote"
          />
          <TurnCutMark v-if="historyFallbackCut" :cut="historyFallbackCut" />
          <PromptSuggestionChip
            v-if="historySuggestion && currentRunId"
            :run-id="currentRunId"
            :text="historySuggestion"
            @use="insertCaptureRef"
          />
          <!-- Newer records below the loaded window (only after a jump into
               the middle of the log). Scrolling down loads them too. -->
          <div v-if="historyHasMoreBelow" class="search-skip mt-3 flex justify-center">
            <button
              type="button"
              class="rounded-full border border-border bg-muted/60 px-3 py-1 text-2xs text-foreground/70 hover:bg-accent/60 transition-colors cursor-pointer disabled:opacity-50"
              :disabled="historyLoadingMore"
              @click="showLaterHistory"
            >
              {{ historyLoadingMore ? t('common.loading') : t('run.showLater', { count: HISTORY_PAGE_STEP }) }}
            </button>
          </div>
        </template>
        <div
          v-else
          v-file-links
          v-mermaid
          v-copy-code
          v-html="historyLegacyHtml"
          class="markdown-output text-sm leading-relaxed text-foreground"
          @click="onProseClick"
        />
      </div>

      <!-- Live output. While it follows, scroll anchoring is off: Chromium (WebView2)
           would lower scrollTop when a block above shrinks, which reads as a scroll up. -->
      <div
        v-else-if="hasLiveOutput"
        ref="outputEl"
        class="chat-text flex-1 min-h-0 overflow-auto pl-6 pr-14 py-5 text-md leading-[1.6]"
        :style="{ overflowAnchor: stickToBottom ? 'none' : undefined }"
        @scroll="onOutputScroll"
        @pointerdown="onOutputPointerDown"
      >
        <!-- The live copy may not hold the log from its start (resumed from a
             history window, or opened mid-run): older records page in from disk. -->
        <div v-if="liveHasStream && liveHasMore" class="search-skip mb-3 flex justify-center">
          <button
            type="button"
            class="rounded-full border border-border bg-muted/60 px-3 py-1 text-2xs text-foreground/70 hover:bg-accent/60 transition-colors cursor-pointer disabled:opacity-50"
            :disabled="liveLoadingMore"
            @click="showEarlierLive"
          >
            {{ liveLoadingMore ? t('common.loading') : t('run.showEarlier', { count: HISTORY_PAGE_STEP }) }}
          </button>
        </div>
        <StreamLog
          v-if="liveHasStream"
          :entries="liveEntries"
          :run-id="currentRunId"
          :running="currentStatus === 'running'"
          :live-status="session?.liveStatus ?? null"
          :render-text="renderText"
          :file-matcher="fileMatcher"
          :file-exists="fileExists"
          :file-list-version="fileListVersion"
          :path-checker="pathChecker"
          :project-path="project?.path"
          :group-steps="!uiLayout.zen"
          :zen-hidden="liveZenHidden"
          :steps-command="uiLayout.stepsCommand"
          :find-query="findOpen ? runFind.query.value : ''"
          :find-case-sensitive="runFind.caseSensitive.value"
          :quote-sets="quoteSets"
          :quote-reveal="quoteReveal"
          :agent-card-jump="agentCardJump"
          :open-subagent="agentsDetached ? undefined : showSubagent"
          @open-file="openFile"
          @open-url="onOpenUrl"
          @quote-jump="jumpToQuote"
        />
        <template v-else>
          <div
            v-file-links
            v-mermaid
            v-copy-code
            v-html="liveLegacyHtml"
            class="markdown-output text-sm leading-relaxed text-foreground"
            @click="onProseClick"
          />
          <div v-if="currentStatus === 'running'" class="text-emerald-500 dark:text-emerald-400 animate-pulse mt-1 select-none font-mono text-xs">▌</div>
        </template>
        <TurnCutMark v-if="liveHasStream && liveFallbackCut" :cut="liveFallbackCut" />
        <PromptSuggestionChip
          v-if="liveSuggestion && currentRunId"
          :run-id="currentRunId"
          :text="liveSuggestion"
          @use="insertCaptureRef"
        />
      </div>

      <!-- Empty state -->
      <div v-else class="flex-1 flex items-center justify-center p-4">
        <div class="text-center max-w-xs">
          <Terminal class="h-8 w-8 text-foreground/20 mx-auto mb-3" />
          <template v-if="currentRunId && currentStatus === 'fetched'">
            <p class="text-xs font-medium text-warning/80 font-mono mb-1">{{ t('run.notRun') }}</p>
            <!-- A fresh session needs a typed goal; an issue/PR can Run on its
                 default prompt. -->
            <p class="text-2xs text-foreground/40 leading-relaxed">
              {{ currentIsSession ? t('run.notRunSessionHint') : t('run.notRunHint') }}
            </p>
          </template>
          <p v-else class="text-xs text-foreground/30 font-mono">
            {{ t('run.fetchIssueOrPrThenRun') }}
          </p>
        </div>
      </div>

      <!-- The pending permission request / question, answerable without leaving
           the conversation (the permission window stays open too). -->
      <InlinePermissionBlock v-if="currentRunId" :run-id="currentRunId" />
      <!-- Run state changes for screen readers (never streamed text). -->
      <RunStatusAnnouncer v-if="currentRunId" />

      <!-- Floating column at the bottom right (after AWOG's SessionTranscript):
           the prompt minimap (SE-16), Top, the prompt navigator — previous
           prompt · n/N (opens the prompt list) · next prompt — then Latest,
           then Side chat. Top and Latest always keep their
           place, hidden while there is nowhere to go; Top sits above the
           navigator so its empty slot never opens a gap between the navigator
           and Latest. The log keeps a right gutter (pr-14) for it. -->
      <div
        v-if="isViewingHistory ? historyHasStream : hasLiveOutput"
        class="pointer-events-none absolute bottom-4 right-4 z-10 flex flex-col items-center gap-1.5"
      >
        <TurnMinimap
          v-if="showTurnNav"
          :turns="navTurns"
          :active="currentTurnSeq"
          :live="!isViewingHistory && currentStatus === 'running' ? navTurns.length - 1 : -1"
          :scroll-el="isViewingHistory ? historyEl : outputEl"
          @jump="(seq) => jumpToSessionTurn(seq, true)"
        />
        <button
          type="button"
          :class="[JUMP_BTN, !canJumpTop && JUMP_OFF]"
          :title="t('run.scrollToTop')"
          :aria-label="t('run.scrollToTop')"
          :aria-hidden="!canJumpTop || undefined"
          :tabindex="canJumpTop ? undefined : -1"
          @click="scrollToFirstTurn"
        >
          <ChevronsUp class="h-4 w-4" />
        </button>
        <div
          v-if="showTurnNav"
          class="pointer-events-auto flex min-w-8 flex-col items-center rounded-full px-0.5 border border-border bg-card py-0.5 shadow-md"
          role="group"
          :aria-label="t('run.promptNav')"
        >
          <button
            type="button"
            :class="NAV_BTN"
            :title="t('run.prevPrompt')"
            :aria-label="t('run.prevPrompt')"
            @click="prevTurn"
          >
            <ChevronUp class="h-3.5 w-3.5" />
          </button>
          <DropdownMenu align="right" prefer="above" @update:open="onTurnMenuToggle">
            <template #trigger>
              <button
                type="button"
                class="rounded px-0.5 text-2xs font-mono tabular-nums text-foreground/70 transition-colors hover:bg-accent/60 hover:text-foreground cursor-pointer"
                :title="t('run.promptList')"
                :aria-label="t('run.promptList')"
              >{{ turnCounterLabel(currentTurnSeq, navTurns.length) }}</button>
            </template>
            <div class="max-h-96 w-[24rem] max-w-[80vw] overflow-y-auto">
              <DropdownLabel class="px-2.5 pt-1 pb-1.5">
                {{ t('run.promptList') }}
              </DropdownLabel>
              <DropdownItem
                v-for="(turn, ti) in navTurns"
                :key="ti"
                :variant="ti === activeTurnSeq ? 'primary' : 'default'"
                class="!items-start"
                @click="jumpToSessionTurn(ti, true)"
              >
                <span
                  class="mt-px flex h-4 min-w-4 shrink-0 items-center justify-center rounded px-1 text-2xs font-mono tabular-nums"
                  :class="ti === activeTurnSeq ? 'bg-primary/15 text-primary' : 'bg-muted text-foreground/45'"
                >{{ ti + 1 }}</span>
                <span
                  class="min-w-0 flex-1 whitespace-normal break-words leading-snug line-clamp-2"
                  :class="turn.label ? '' : 'italic text-foreground/40'"
                >{{ turn.label || t('run.promptNoText') }}</span>
              </DropdownItem>
            </div>
          </DropdownMenu>
          <button
            type="button"
            :class="NAV_BTN"
            :title="t('run.nextPrompt')"
            :aria-label="t('run.nextPrompt')"
            @click="nextTurn"
          >
            <ChevronDown class="h-3.5 w-3.5" />
          </button>
        </div>
        <button
          type="button"
          :class="[JUMP_BTN, !canJumpLatest && JUMP_OFF]"
          :title="t('run.scrollToLatest')"
          :aria-label="t('run.scrollToLatest')"
          :aria-hidden="!canJumpLatest || undefined"
          :tabindex="canJumpLatest ? undefined : -1"
          @click="jumpToLatest"
        >
          <ChevronsDown class="h-4 w-4" />
        </button>
        <!-- Side chat sits under Latest and stays clickable when Latest is hidden;
             a second click hides it. Not in a session window. -->
        <button
          v-if="sideChat?.available.value"
          type="button"
          :class="[JUMP_BTN, sideChat?.shown.value && JUMP_ON]"
          :title="t('run.sideChat.open')"
          :aria-label="t('run.sideChat.open')"
          :aria-pressed="!!sideChat?.shown.value"
          @click="sideChat?.toggle()"
        >
          <MessagesSquare class="h-4 w-4" />
        </button>
      </div>
      </div>

      <!-- The permission / question prompt is no longer an inline drawer:
           it pops out into its own window the instant a request arrives
           (see the openPermissionPopout watch), so the chat is never
           covered. -->
    </div>
  </div>
</template>
