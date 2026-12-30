<script setup lang="ts">
// One sub-agent opened in the agents panel (UX-111): its prompt (folded), its
// steps (SubagentGroup, open), its result once it ended, and a way to the
// Agent card in the transcript. New steps scroll into view only while the
// reader is at the bottom: scrolled up to read, the view stays put. With no
// steps loaded (card outside the loaded log), they come from its own
// transcript, as does the answer of a background agent that handed none back
// (UX-113, useSubagentTranscript).
import { computed, nextTick, onMounted, ref, watch, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { SectionLabel } from '@/components/ui'
import {
  ArrowLeft, Bot, ChevronRight, ClipboardList, FilePen, FilePlus2, FileText, Globe, ListTodo, LocateFixed,
  MessageCircleQuestion, Search, Server, Terminal, Wrench,
} from 'lucide-vue-next'
import { toolStyle as toolLook, type ToolIconName } from '@/lib/toolStyle'
import { hrefFileRef } from '@/lib/fileLinks'
import { formatRunningDuration } from '@/lib/runningDuration'
import { isActive, type SubagentRow } from '@/lib/subagentList'
import { tierLabel } from '@/lib/subagentModel'
import { transcriptAnswer, transcriptSteps } from '@/lib/subagentDisk'
import { IS_AGENTS_WINDOW } from '@/lib/windowMode'
import RoutingRating from './RoutingRating.vue'
import SubagentGroup from './SubagentGroup.vue'
import SubagentStateIcon from './SubagentStateIcon.vue'
import { useRunSession } from './useRunSession'
import { useSubagentTranscript } from './useSubagentTranscript'

const props = defineProps<{ row: SubagentRow }>()
defineEmits<{ back: [] }>()
const { t } = useI18n()
const { openLink } = useOpenExternal()
const { subagentEntries, subagentChildren, subagentEntryOf, renderText, jumpToAgentCard, fileMatcher, openFile, currentRunId } = useRunSession()

const entry = computed(() => subagentEntryOf(props.row))
const loaded = computed(() => (props.row.card !== undefined ? subagentChildren.value.get(props.row.card) : undefined))
const report = computed(() => (entry.value?.kind === 'tool' ? entry.value.task?.report : undefined))
const ended = computed(() => !isActive(props.row.state))
const transcript = useSubagentTranscript(
  () => props.row,
  () => !loaded.value?.length || (props.row.background && ended.value && !report.value),
)
const stepEntries = computed(() => (loaded.value?.length ? subagentEntries.value : transcript.entries.value))
const steps = computed(() => (loaded.value?.length ? loaded.value : transcriptSteps(transcript.entries.value)))
const prompt = computed(() => {
  const input = entry.value?.kind === 'tool' ? entry.value.input : undefined
  const p = input && typeof input === 'object' ? (input as Record<string, unknown>).prompt : undefined
  return typeof p === 'string' ? p : ''
})
// A background call's result only says it launched: its answer is the hand-back report, else its transcript's last text.
const result = computed(() => {
  if (entry.value?.kind !== 'tool' || !ended.value) return undefined
  if (!props.row.background) return entry.value.result
  const content = report.value || transcriptAnswer(transcript.entries.value)
  return content ? { content, is_error: props.row.state === 'error' } : undefined
})
// Only an Agent call is recorded for routing; a `task:` row has no call id to rate.
const rateable = computed(() => ended.value && !props.row.key.startsWith('task:') && !!currentRunId.value)
const promptOpen = ref(false)

// Same icons as the Agent card's steps (StreamLog maps lib/toolStyle's names the same way).
const TOOL_ICONS: Record<ToolIconName, Component> = {
  Server, Terminal, FilePen, FilePlus2, FileText, Search, Globe, ListTodo, Bot, MessageCircleQuestion, ClipboardList, Wrench,
}
function toolStyle(name: string) {
  const s = toolLook(name)
  return { ...s, icon: TOOL_ICONS[s.iconName] }
}

// Follow new steps while the reader sits at the bottom.
const scroller = ref<HTMLElement | null>(null)
let atBottom = true
function onScroll() {
  const el = scroller.value
  if (el) atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24
}
onMounted(onScroll)
watch(() => steps.value.length, async () => {
  if (!atBottom) return
  await nextTick()
  scroller.value?.scrollTo({ top: scroller.value.scrollHeight })
})

// A link in the result never navigates the webview: URLs open in the browser, files in the viewer.
function onResultClick(e: MouseEvent) {
  const a = (e.target as HTMLElement).closest('a')
  if (!a) return
  e.preventDefault()
  const href = a.getAttribute('href') ?? ''
  if (/^(https?:|mailto:)/i.test(href)) {
    openLink(href, 'subagent.openLink')
    return
  }
  const ref = hrefFileRef(href)
  const path = ref ? fileMatcher(ref.path) : null
  if (ref && path) openFile(path, ref.line)
}
</script>

<template>
  <div ref="scroller" class="min-h-0 flex-1 overflow-y-auto" @scroll="onScroll">
    <button
      type="button"
      class="flex w-full items-center gap-1.5 border-b border-border/30 px-3 py-1.5 text-xs text-muted-foreground transition-colors cursor-pointer hover:bg-accent/40 hover:text-foreground"
      @click="$emit('back')"
    >
      <ArrowLeft class="h-3.5 w-3.5 shrink-0" />
      {{ t('agents.backToList') }}
    </button>
    <div class="flex flex-col gap-1 px-3 py-2">
      <div class="flex min-w-0 items-center gap-1.5 text-xs">
        <SubagentStateIcon :state="row.state" />
        <span class="shrink-0 font-mono font-semibold text-foreground/80">{{ row.type || t('streamLog.agent') }}</span>
        <span class="text-2xs text-muted-foreground">{{ t(`agents.state.${row.state}`) }}</span>
        <span v-if="tierLabel(row)" class="ml-auto truncate font-mono text-2xs text-muted-foreground" :title="row.model">{{ tierLabel(row) }}</span>
      </div>
      <p class="text-xs text-foreground/80">{{ row.description }}</p>
      <p v-if="row.doing" class="text-2xs text-muted-foreground">{{ row.doing.text }}</p>
      <p v-if="row.quietMs" class="text-2xs text-warning">{{ t('agents.quietFor', { time: formatRunningDuration(row.quietMs) }) }}</p>
      <!-- The agents window (UX-119) has no transcript to jump to. -->
      <button
        v-if="row.card !== undefined && !IS_AGENTS_WINDOW"
        type="button"
        class="flex w-fit items-center gap-1 text-2xs text-muted-foreground transition-colors cursor-pointer hover:text-foreground"
        @click="jumpToAgentCard(row.card)"
      >
        <LocateFixed class="h-3 w-3 shrink-0" />
        {{ t('agents.jumpToCard') }}
      </button>
      <p v-else-if="row.card === undefined" class="text-2xs text-muted-foreground">{{ t('agents.noCard') }}</p>
    </div>
    <div v-if="prompt" class="border-t border-border px-3 py-1.5">
      <button
        type="button"
        class="flex w-fit items-center gap-1.5 text-2xs text-muted-foreground transition-colors cursor-pointer hover:text-foreground"
        :aria-expanded="promptOpen"
        @click="promptOpen = !promptOpen"
      >
        <ChevronRight class="h-3 w-3 shrink-0 transition-transform" :class="{ 'rotate-90': promptOpen }" />
        {{ t('streamLog.task') }}
      </button>
      <pre v-if="promptOpen" class="mt-1 max-h-60 overflow-auto whitespace-pre-wrap break-words font-mono text-2xs text-foreground/70">{{ prompt }}</pre>
    </div>
    <p v-if="transcript.loading.value" class="border-t border-border px-3 py-1.5 text-2xs text-muted-foreground">{{ t('agents.transcriptLoading') }}</p>
    <p v-else-if="transcript.error.value && !steps.length" class="border-t border-border px-3 py-1.5 text-2xs text-muted-foreground">
      {{ t('agents.transcriptError', { error: transcript.error.value }) }}
    </p>
    <SubagentGroup
      v-if="steps.length"
      :entries="stepEntries"
      :children="steps"
      :tool-style="toolStyle"
      default-open
    />
    <div v-if="result" class="border-t border-border px-3 py-2">
      <SectionLabel as="div" class="mb-1">
        {{ result.is_error ? t('streamLog.errorTitle') : t('streamLog.result') }}
        <template #actions>
          <RoutingRating v-if="rateable" :key="row.key" :run-id="currentRunId!" :tool-use-id="row.key" />
        </template>
      </SectionLabel>
      <div
        v-if="!result.is_error"
        class="markdown-output text-xs leading-relaxed text-foreground"
        @click="onResultClick"
        v-html="renderText(result.content)"
      />
      <pre v-else class="max-h-96 overflow-auto whitespace-pre-wrap break-words font-mono text-2xs text-destructive">{{ result.content }}</pre>
    </div>
  </div>
</template>
