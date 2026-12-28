<script setup lang="ts">
// Right pane of the Slack threads window: header, status banners, then the
// thread itself — the parent message, an "N replies" divider, the replies
// (Slack-style grouping of consecutive messages), and a "New" divider before the
// replies that arrived since the thread was last seen. A legacy snapshot that
// has no fetched messages yet renders its old markdown + files instead.
//
// A thread opens scrolled to its newest message. Refetches keep the scroll
// position; when the reader is at the bottom, new messages scroll into view.
// The image lightbox lives here (it steps through every image of the thread).
// The reply composer (Vietnamese → English, then post) sits under the thread.
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { convertFileSrc } from '@/lib/tauri'
import { openUrl, revealItemInDir } from '@tauri-apps/plugin-opener'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useMarkdown } from '@/lib/markdown'
import type { MrkdwnContext } from '@/lib/slackMrkdwn'
import { slackFileAction } from '@/lib/slackFileOpen'
import { groupMessages } from '@/lib/slackThreadUtils'
import {
  isBusy,
  openSlackFile,
  type SlackFile,
  type SlackThreadProgress,
  type SlackThreadRunLink,
  type SlackThreadView,
} from '@/stores/slackThreads'
import SlackThreadHeader from './SlackThreadHeader.vue'
import SlackThreadBanner from './SlackThreadBanner.vue'
import SlackMessage from './SlackMessage.vue'
import SlackMessageFiles from './SlackMessageFiles.vue'
import SlackImageLightbox from './SlackImageLightbox.vue'
import SlackReplyComposer from './SlackReplyComposer.vue'
import type { SessionLink } from '@/lib/sessionLinks'
import { usePageFind } from '@/composables/usePageFind'
import { useSelectionSurface } from '@/composables/useSelectionSurface'
import { SCREEN_SELECTION } from '@/lib/selectionScreens'
import FindBar from '@/components/FindBar.vue'
import { canReply, canRetryFailed, showsOriginal } from '@/lib/threadTranslate'
import { backendErrorText } from '@/lib/backendError'

const props = defineProps<{
  view: SlackThreadView
  /** Sessions linked to the thread (header chips). */
  links: SlackThreadRunLink[]
  progress: SlackThreadProgress | null
  /** Window-wide "Show original" toggle. */
  showOriginal: boolean
  /** New-message count when the thread was opened (before it was marked seen). */
  newCount: number
  renaming: boolean
  refreshing: boolean
  /** Copy ID just fired (header ⋯ menu tick). */
  copiedId: boolean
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
  openMcp: []
  setProject: [projectId: string | null]
  openRun: [link: SessionLink]
  unlinkRun: [link: SessionLink]
  linkRun: [runId: string]
  newSession: []
  copyId: []
  delete: []
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { renderText, loadMarkdown } = useMarkdown()
loadMarkdown()

const scroller = ref<HTMLElement | null>(null)

const ctx = computed<MrkdwnContext>(() => ({
  users: props.view.users,
  channels: props.view.channels,
  workspaceDomain: props.view.workspaceDomain,
}))

const rows = computed(() => groupMessages(props.view.messages))
const replyCount = computed(() => rows.value.filter((r) => !r.isParent).length)
const translating = computed(() => props.view.fetchStatus === 'translating')

/** Index (in rows) of the first new reply, or -1. */
const firstNewIndex = computed(() => {
  if (props.newCount <= 0 || props.newCount > replyCount.value) return -1
  return rows.value.length - props.newCount
})

const filesById = computed(() => new Map(props.view.files.map((f) => [f.id, f])))

function filesOf(fileIds: string[]): SlackFile[] {
  return fileIds.map((id) => filesById.value.get(id)).filter((f): f is SlackFile => !!f)
}

// ── Per-message original / translation override (resets per thread) ─────────

const flipped = ref<Set<string>>(new Set())

function toggleMessage(ts: string) {
  const next = new Set(flipped.value)
  if (next.has(ts)) next.delete(ts)
  else next.add(ts)
  flipped.value = next
}

function showOriginalFor(ts: string): boolean {
  return showsOriginal(props.view.translate, props.showOriginal, flipped.value.has(ts))
}

// ── Legacy snapshot ─────────────────────────────────────────────────────────

const showLegacy = computed(() => props.view.legacy && props.view.messages.length === 0)
const legacyFiles = computed(() => props.view.files.filter((f) => f.slackFileId === null))

/** The old markdown with bundled-file links re-pointed at the stored files. */
const legacyHtml = computed(() => {
  let md = props.view.legacyContent ?? ''
  for (const f of legacyFiles.value) {
    if (!f.filePath) continue
    const url = convertFileSrc(f.filePath)
    for (const ref of new Set([f.name, `./${f.name}`, encodeURI(f.name)])) {
      md = md.split(`](${ref})`).join(`](${url})`)
    }
  }
  return renderText(md)
})

function onLegacyClick(e: MouseEvent) {
  const anchor = (e.target as HTMLElement).closest('a') as HTMLAnchorElement | null
  if (!anchor) return
  e.preventDefault()
  const href = anchor.getAttribute('href') ?? ''
  const file = legacyFiles.value.find((f) => f.filePath && convertFileSrc(f.filePath) === href)
  const action = file ? slackFileAction(file) : 'none'
  if (file?.filePath && (action === 'open' || action === 'reveal')) {
    // An executable is shown in its folder, never run from one click.
    const opened = action === 'open' ? openSlackFile(file.id) : revealItemInDir(file.filePath)
    opened.catch((err) => toastError(err, { fallback: t('slackThread.file.openFailed', { error: backendErrorText(err, t) }) }))
  } else if (/^(https?:|mailto:)/i.test(href)) {
    openUrl(href).catch((err) => toast.error(t('common.openLinkFailed'), undefined, undefined, backendErrorText(err, t)))
  }
}

// ── Lightbox ────────────────────────────────────────────────────────────────

const images = computed(() => {
  const ordered: SlackFile[] = []
  const seen = new Set<string>()
  const push = (f: SlackFile | undefined) => {
    if (f && f.isImage && f.filePath && !seen.has(f.id)) {
      seen.add(f.id)
      ordered.push(f)
    }
  }
  for (const m of props.view.messages) m.fileIds.forEach((id) => push(filesById.value.get(id)))
  props.view.files.forEach(push)
  return ordered
})
const lightboxId = ref<string | null>(null)

// ── Scroll ──────────────────────────────────────────────────────────────────

let stickToBottom = false
/** The reader is at the bottom: images that load later keep it there. */
let followBottom = true

function isAtBottom(el: HTMLElement): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight < 24
}

function scrollToBottom() {
  const el = scroller.value
  if (el) el.scrollTop = el.scrollHeight
}

function onScroll() {
  if (scroller.value) followBottom = isAtBottom(scroller.value)
}

// Images (inline files, avatars) grow the thread after it rendered.
function onMediaLoad() {
  if (followBottom) scrollToBottom()
}

// A thread opens on its newest message.
onMounted(scrollToBottom)

watch(
  () => props.view.id,
  async () => {
    flipped.value = new Set()
    lightboxId.value = null
    selectionSurface.dismiss()
    followBottom = true
    await nextTick()
    scrollToBottom()
  },
)

// Before the DOM updates: was the reader at the bottom? After: follow new messages.
watch(
  () => props.view.messages.length,
  () => {
    const el = scroller.value
    stickToBottom = !!el && isAtBottom(el)
  },
  { flush: 'pre' },
)
watch(
  () => props.view.messages.length,
  (now, before) => {
    const el = scroller.value
    if (el && stickToBottom && now > (before ?? 0)) el.scrollTop = el.scrollHeight
  },
  { flush: 'post' },
)

// ── Selection ───────────────────────────────────────────────────────────────
// Selected text in the thread gets the shared selection toolbar. Copy MD maps
// it back only onto a legacy snapshot's markdown: messages are Slack mrkdwn,
// whose source (`<@U…>`, `<url|label>`) is not markdown, so they copy as shown.
const selectionSurface = useSelectionSurface({
  el: scroller,
  allow: SCREEN_SELECTION.slackThread,
  markdownSource: () => (showLegacy.value ? [props.view.legacyContent ?? ''] : []),
})

// ── Find (⌘F) ───────────────────────────────────────────────────────────────
// Re-rendering (another thread, a refetch, original ⇄ translation) detaches
// the old matches.
const find = usePageFind(scroller)
const findOpen = find.open
watch(
  () => [props.view.id, props.view.messages, props.view.legacyContent, props.view.translate, props.showOriginal, flipped.value],
  find.refresh,
)
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col">
    <SlackThreadHeader
      :thread="view"
      :links="links"
      :renaming="renaming"
      :show-original="showOriginal"
      :refreshing="refreshing || isBusy(view.fetchStatus)"
      :copied-id="copiedId"
      :can-retry-failed="canRetryFailed(view)"
      @start-rename="emit('startRename')"
      @commit-rename="emit('commitRename', $event)"
      @cancel-rename="emit('cancelRename')"
      @toggle-original="emit('toggleOriginal')"
      @refresh="emit('refresh')"
      @retranslate="emit('retranslate')"
      @set-translate="emit('setTranslate', $event)"
      @retry-failed="emit('retryFailed')"
      @open-in-slack="emit('openInSlack')"
      @set-project="emit('setProject', $event)"
      @open-run="emit('openRun', $event)"
      @unlink-run="emit('unlinkRun', $event)"
      @link-run="emit('linkRun', $event)"
      @new-session="emit('newSession')"
      @copy-id="emit('copyId')"
      @delete="emit('delete')"
    />
    <SlackThreadBanner
      :thread="view"
      :progress="progress"
      @retry="emit('refresh')"
      @open-mcp="emit('openMcp')"
    />

    <!-- Zero-height anchor: the bar floats over the thread's top edge. -->
    <div v-if="findOpen" class="relative z-20 h-0 shrink-0">
      <FindBar :find="find" class="absolute top-2 right-4" />
    </div>
    <div
      ref="scroller"
      class="min-h-0 flex-1 overflow-y-auto py-3"
      @scroll.passive="onScroll"
      @load.capture="onMediaLoad"
    >
      <!-- Legacy snapshot: the old markdown + its files until a re-fetch succeeds. -->
      <div v-if="showLegacy" class="px-5">
        <div class="markdown-output text-sm" @click="onLegacyClick" v-html="legacyHtml" />
        <SlackMessageFiles :files="legacyFiles" class="mt-3" @open-image="lightboxId = $event" />
      </div>

      <p v-else-if="rows.length === 0" class="px-5 py-6 text-sm text-muted-foreground">
        {{ t('slackThread.empty') }}
      </p>

      <template v-for="(row, i) in rows" v-else :key="row.message.ts">
        <div
          v-if="i === firstNewIndex"
          class="my-2 flex items-center gap-2 px-5 text-2xs font-semibold text-destructive"
        >
          <span class="h-px flex-1 bg-destructive/50" />
          {{ t('slackThread.message.newDivider') }}
        </div>
        <SlackMessage
          :message="row.message"
          :continued="row.continued && i !== firstNewIndex"
          :ctx="ctx"
          :user="row.message.userId ? view.users[row.message.userId] ?? null : null"
          :files="filesOf(row.message.fileIds)"
          :show-original="showOriginalFor(row.message.ts)"
          :translate-on="view.translate"
          :translating="translating"
          @toggle-original="toggleMessage(row.message.ts)"
          @open-image="lightboxId = $event"
        />
        <div
          v-if="row.isParent && replyCount > 0"
          class="my-2 flex items-center gap-3 px-5 text-xs text-muted-foreground"
        >
          <span class="shrink-0 font-medium">{{ t('slackThread.replies', { n: replyCount }, replyCount) }}</span>
          <span class="h-px flex-1 bg-border" />
        </div>
      </template>
    </div>

    <SlackReplyComposer v-if="view.threadUrl && canReply(view.source)" :thread-id="view.id" />

    <SlackImageLightbox
      v-if="lightboxId"
      :images="images"
      :current-id="lightboxId"
      @select="lightboxId = $event"
      @close="lightboxId = null"
    />
  </section>
</template>
