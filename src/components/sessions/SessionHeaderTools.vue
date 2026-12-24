<script setup lang="ts">
// The Conversation's tools in the session header, between Bookmarks and Find: the fork source link,
// Zen mode, show / fold the steps, the issue / PR Content column and the changed-files count.
// Icon-only with a tooltip. Below 28rem of header width they fold into one menu (a container query
// on RunHeader's `@container/header`), so the header stays one row in a narrow centre column.
import { computed, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, ChevronsDownUp, ChevronsUpDown, FileText, Focus, GitFork, SlidersHorizontal } from 'lucide-vue-next'
import MentionedFiles from '@/components/MentionedFiles.vue'
import { Button, DropdownItem, DropdownMenu } from '@/components/ui'
import { forkSource } from '@/lib/runFork'
import { writtenFileCount } from '@/lib/editStats'
import { IS_MAC, effectiveKeymap } from '@/lib/appMenu'
import { ZEN_ACTION, formatAccelerator } from '@/lib/keymap'
import { useRunSession } from './useRunSession'

interface Tool {
  key: string
  icon: Component
  /** Button aria-label. */
  label: string
  /** Menu row text, when shorter than `label`. */
  rowText?: string
  tip: string
  /** Set for toggles only: drives `aria-pressed` / `aria-checked` and the "on" tint. */
  pressed?: boolean
  disabled?: boolean
  accel?: string
  run: () => void
}

const { t } = useI18n()
const {
  currentRun, runsStore, runLabel, loadRunLog, isSessionWindow, uiLayout, liveHasStream, historyHasStream,
  isViewingHistory, canToggleContent, contentVisible, showContent, mentionedFileEntries,
} = useRunSession()

// A fork names the session it came from, and opens it (not from a pop-out,
// which stays on its one session).
const forkedFrom = computed(() => forkSource(currentRun.value, runsStore.runs))
const forkSourceRun = computed(() => (forkedFrom.value && forkedFrom.value !== 'gone' ? forkedFrom.value : null))
const forkLinkable = computed(() => !!forkSourceRun.value && !isSessionWindow)
const forkTip = computed(() => {
  if (!forkSourceRun.value) return `${t('run.fork.fromGone')}. ${t('run.fork.fromGoneTitle')}`
  return `${t('run.fork.from', { title: runLabel(forkSourceRun.value) })}. ${t('run.fork.fromTitle')}`
})
const hasSteps = computed(() => (isViewingHistory.value ? historyHasStream.value : liveHasStream.value))
const zenAccel = computed(() => {
  const accel = effectiveKeymap().get(ZEN_ACTION)
  return accel ? formatAccelerator(accel, IS_MAC) : ''
})
const zenTip = computed(() => {
  const label = uiLayout.zen ? t('streamLog.zen.off') : t('streamLog.zen.on')
  return zenAccel.value ? `${label} (${zenAccel.value})` : label
})
const writtenCount = computed(() => writtenFileCount(mentionedFileEntries.value))

function openForkSource() {
  if (forkLinkable.value && forkSourceRun.value) void loadRunLog(forkSourceRun.value.id)
}

// One list for both forms (buttons, narrow menu), so they always show the same tools.
const tools = computed<Tool[]>(() => {
  const list: Tool[] = []
  if (forkedFrom.value) {
    list.push({
      key: 'fork', icon: GitFork, label: forkTip.value, tip: forkTip.value, disabled: !forkLinkable.value,
      rowText: forkSourceRun.value ? t('run.fork.from', { title: runLabel(forkSourceRun.value) }) : t('run.fork.fromGone'),
      run: openForkSource,
    })
  }
  // Zen mode (useZenMode): hides tool calls, thinking and narration.
  if (hasSteps.value) {
    list.push({
      key: 'zen', icon: Focus, label: t('streamLog.zen.on'), tip: zenTip.value, pressed: uiLayout.zen,
      accel: zenAccel.value, run: () => uiLayout.toggleZen(),
    })
  }
  // Open every step block and thinking entry, or fold them all — only the ones shown at the click;
  // later turns start folded. Alternates with the last click. Zen folds nothing, so it has no use then.
  if (hasSteps.value && !uiLayout.zen) {
    const open = uiLayout.stepsCommand.open
    const label = open ? t('streamLog.activity.collapseAll') : t('streamLog.activity.expandAll')
    list.push({
      key: 'steps', icon: open ? ChevronsDownUp : ChevronsUpDown, label, tip: label,
      run: () => uiLayout.applyStepsToAll(!open),
    })
  }
  // Issue / PR runs only: opens the fetched Content as a left split column. Sessions have no Content.
  if (canToggleContent.value) {
    list.push({
      key: 'content', icon: FileText, label: t('run.toggleContentPanel'), tip: t('run.toggleContentPanel'),
      pressed: contentVisible.value, run: () => { showContent.value = !showContent.value },
    })
  }
  return list
})
</script>

<template>
  <div v-if="tools.length || writtenCount" class="flex shrink-0 items-center gap-1">
    <div class="hidden items-center gap-1 @[28rem]/header:flex">
      <!-- Button drops pointer events when disabled; a disabled tool keeps hover so its tooltip says why. -->
      <Button
        v-for="tool in tools"
        :key="tool.key"
        variant="ghost"
        size="icon-sm"
        :disabled="tool.disabled"
        :title="tool.tip"
        :aria-label="tool.label"
        :aria-pressed="tool.pressed"
        :class="{
          'bg-primary/15 text-primary hover:text-primary': tool.pressed,
          'disabled:pointer-events-auto disabled:cursor-default disabled:active:scale-100': tool.disabled,
        }"
        @click="tool.run()"
      >
        <component :is="tool.icon" class="h-3.5 w-3.5" aria-hidden="true" />
      </Button>
      <MentionedFiles :count="writtenCount" />
    </div>
    <div class="flex @[28rem]/header:hidden">
      <DropdownMenu align="right">
        <template #trigger>
          <Button variant="ghost" size="icon-sm" :title="t('run.sessionTools')" :aria-label="t('run.sessionTools')">
            <SlidersHorizontal class="h-3.5 w-3.5" aria-hidden="true" />
          </Button>
        </template>
        <DropdownItem
          v-for="tool in tools"
          :key="tool.key"
          class="max-w-80"
          :role="tool.pressed === undefined ? 'menuitem' : 'menuitemcheckbox'"
          :aria-checked="tool.pressed"
          :disabled="tool.disabled"
          :title="tool.tip"
          @click="tool.run()"
        >
          <component :is="tool.icon" class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span class="min-w-0 flex-1 truncate">{{ tool.rowText ?? tool.label }}</span>
          <span v-if="tool.accel" class="text-muted-foreground">{{ tool.accel }}</span>
          <Check v-if="tool.pressed !== undefined" class="h-3.5 w-3.5 shrink-0 text-primary" :class="{ invisible: !tool.pressed }" aria-hidden="true" />
        </DropdownItem>
        <MentionedFiles :count="writtenCount" item />
      </DropdownMenu>
    </div>
  </div>
</template>
