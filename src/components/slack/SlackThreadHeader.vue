<script setup lang="ts">
// Header of the thread pane: the title (click it or the pencil button → inline rename) over
// `#channel · workspace`; on the right the thread's project + its "Sessions"
// menu (linked sessions, link one — LinkedSessionsMenu), both bordered xs
// controls, then the icon-only thread actions (label in tooltip + aria-label) —
// whole-thread "Show original" toggle (primary while on), Refresh (spinner +
// disabled while a job runs), Open in Slack / Discord / Telegram (by the thread's source) and the ⋯ menu (New session from
// this thread — disabled without a project · Copy ID · Translate this thread
// (checkable) · Retry failed translations — only with a failed message ·
// Re-translate — disabled while a job runs · Delete). With translation off the
// thread shows its originals: Show original and Re-translate go and the meta
// line says so. The host confirms deletes and shows the toasts.
//
// Narrow pane: the title gives way first (down to 6rem), then the project name
// truncates.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, ExternalLink, Languages, Pencil, PencilLine, RefreshCcw, RefreshCw, RotateCcw } from 'lucide-vue-next'
import { Button, DropdownItem } from '@/components/ui'
import InlineRenameInput from '@/components/InlineRenameInput.vue'
import ProjectSelect from '@/components/ProjectSelect.vue'
import { returnFocusFrom } from '@/lib/dialogFocus'
import { isImeKey } from '@/lib/imeKey'
import { formatFullDate } from '@/lib/slackThreadUtils'
import { notFetchedText, openLinkLabelKey, threadSourceOf } from '@/lib/threadSources'
import { isBusy, type SlackThreadRunLink, type SlackThreadSummary } from '@/stores/slackThreads'
import LinkedSessionsMenu from '@/components/sessions/LinkedSessionsMenu.vue'
import DetailActionsMenu from '@/components/sessions/DetailActionsMenu.vue'
import type { SessionLink } from '@/lib/sessionLinks'

const props = defineProps<{
  thread: SlackThreadSummary
  /** Sessions linked to the thread. */
  links: SlackThreadRunLink[]
  renaming: boolean
  showOriginal: boolean
  refreshing: boolean
  /** Copy ID just fired: its icon becomes a tick. */
  copiedId: boolean
  /** Translation is on and a message failed (lib/threadTranslate `canRetryFailed`). */
  canRetryFailed: boolean
}>()

const emit = defineEmits<{
  startRename: []
  commitRename: [title: string]
  cancelRename: []
  toggleOriginal: []
  refresh: []
  retranslate: []
  setTranslate: [on: boolean]
  retryFailed: []
  openInSlack: []
  setProject: [projectId: string | null]
  openRun: [link: SessionLink]
  unlinkRun: [link: SessionLink]
  linkRun: [runId: string]
  newSession: []
  copyId: []
  delete: []
}>()

const { t } = useI18n()

// Enter / Esc remove the focused rename input, so focus falls to <body>: put it back on the
// pencil. A blur-commit means the user already picked another spot: leave focus there.
const renameBtn = ref<{ $el: HTMLElement } | null>(null)
let endedByKey = false
function onTitleKeydown(e: KeyboardEvent) {
  if (isImeKey(e)) return
  if (e.key === 'Enter' || e.key === 'Escape') endedByKey = true
}
watch(() => props.renaming, (now) => {
  if (now) {
    endedByKey = false
    return
  }
  const byKey = endedByKey
  endedByKey = false
  if (byKey) void nextTick(() => returnFocusFrom(null, renameBtn.value?.$el, document, { lostToBody: true }))
})

const busy = computed(() => props.refreshing || isBusy(props.thread.fetchStatus))
// The link opens where the thread lives: never "Open in Slack" on a Discord thread.
const openLabel = computed(() => openLinkLabelKey(threadSourceOf(props.thread)))

const meta = computed(() => {
  const th = props.thread
  const channel = th.channel ? `#${th.channel}` : th.channelId ? `#${th.channelId}` : ''
  return [channel, th.workspace ?? th.workspaceDomain ?? ''].filter(Boolean).join(' · ')
})

const metaTitle = computed(() =>
  props.thread.fetchedAt
    ? t('slackThread.header.fetchedAt', { date: formatFullDate(props.thread.fetchedAt) })
    : t(notFetchedText(props.thread).key, notFetchedText(props.thread).params),
)
</script>

<template>
  <div class="flex shrink-0 items-center gap-1.5 border-b border-border py-2 pl-4 pr-3">
    <div class="min-w-[6rem] flex-1">
      <div class="flex min-w-0 items-center gap-1.5">
        <InlineRenameInput
          v-if="renaming"
          class="w-full text-base font-bold leading-snug"
          :value="thread.title"
          :placeholder="t('slackThread.header.renamePlaceholder')"
          :aria-label="t('slackThread.header.rename')"
          @keydown="onTitleKeydown"
          @commit="emit('commitRename', $event)"
          @cancel="emit('cancelRename')"
        />
        <template v-else>
          <h1
            class="min-w-0 cursor-text truncate rounded-sm px-1.5 py-1 -mx-1.5 text-base font-semibold leading-snug transition-colors hover:bg-accent/50"
            :title="`${thread.title}\n${t('slackThread.header.renameHint')}`"
            @click="emit('startRename')"
          >
            {{ thread.title || t('slackThread.untitled') }}
          </h1>
          <Button
            ref="renameBtn"
            variant="ghost"
            size="icon"
            class="shrink-0"
            :title="t('slackThread.header.rename')"
            :aria-label="t('slackThread.header.rename')"
            @click="emit('startRename')"
          >
            <Pencil class="h-3.5 w-3.5" />
          </Button>
          <span
            v-if="thread.titleCustom"
            class="shrink-0 text-muted-foreground"
            :title="t('slackThread.header.renamedHint')"
            :aria-label="t('slackThread.header.renamedHint')"
          >
            <PencilLine class="h-3.5 w-3.5" />
          </span>
        </template>
      </div>
      <p v-if="meta || !thread.translate" class="mt-0.5 truncate text-xs text-muted-foreground" :title="metaTitle">
        {{ meta }}
        <template v-if="!thread.translate">{{ meta ? ' · ' : '' }}{{ t('slackThread.translate.off') }}</template>
      </p>
    </div>

    <div class="flex min-w-0 items-center gap-1.5">
      <!-- The thread's project and its sessions: linking depends on the project. -->
      <div class="w-[11rem] min-w-[5.5rem] shrink">
        <ProjectSelect
          :model-value="thread.projectId"
          variant="outline"
          size="sm"
          :aria-label="t('item.fieldProject')"
          @update:model-value="emit('setProject', $event)"
        />
      </div>
      <LinkedSessionsMenu
        class="shrink-0"
        :project-id="thread.projectId"
        :links="links"
        @open-run="emit('openRun', $event)"
        @unlink-run="emit('unlinkRun', $event)"
        @link="emit('linkRun', $event)"
      />
      <div class="mx-0.5 h-4 w-px shrink-0 bg-border" aria-hidden="true" />
      <Button
        v-if="thread.translate"
        :variant="showOriginal ? 'primary' : 'outline'"
        size="icon"
        class="shrink-0"
        :aria-pressed="showOriginal"
        :title="t('slackThread.header.showOriginal')"
        :aria-label="t('slackThread.header.showOriginal')"
        @click="emit('toggleOriginal')"
      >
        <Languages class="h-3.5 w-3.5" />
      </Button>
      <Button
        variant="outline"
        size="icon"
        class="shrink-0"
        :disabled="busy"
        :title="t('slackThread.header.refresh')"
        :aria-label="t('slackThread.header.refresh')"
        @click="emit('refresh')"
      >
        <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': busy }" />
      </Button>
      <Button
        v-if="thread.threadUrl"
        variant="outline"
        size="icon"
        class="shrink-0"
        :title="t(openLabel)"
        :aria-label="t(openLabel)"
        @click="emit('openInSlack')"
      >
        <ExternalLink class="h-3.5 w-3.5" />
      </Button>
      <DetailActionsMenu
        :new-session-label="t('slackThread.links.newSession')"
        :new-session-hint="thread.projectId ? t('slackThread.links.newSessionHint') : t('slackThread.links.needProject')"
        :can-new-session="!!thread.projectId"
        :copied-id="copiedId"
        @new-session="emit('newSession')"
        @copy-id="emit('copyId')"
        @delete="emit('delete')"
      >
        <DropdownItem
          role="menuitemcheckbox"
          :aria-checked="thread.translate"
          @click="emit('setTranslate', !thread.translate)"
        >
          <Check class="h-3.5 w-3.5 shrink-0 text-primary" :class="{ invisible: !thread.translate }" />
          {{ t('slackThread.translate.toggle') }}
        </DropdownItem>
        <DropdownItem v-if="canRetryFailed" :disabled="busy" @click="emit('retryFailed')">
          <RotateCcw class="h-3.5 w-3.5" />
          {{ t('slackThread.translate.retryFailed') }}
        </DropdownItem>
        <DropdownItem
          v-if="thread.translate"
          :disabled="busy"
          :title="t('slackThread.header.retranslateHint')"
          @click="emit('retranslate')"
        >
          <RefreshCcw class="h-3.5 w-3.5" />
          {{ t('slackThread.header.retranslate') }}
        </DropdownItem>
      </DetailActionsMenu>
    </div>
  </div>
</template>
