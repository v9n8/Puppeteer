<script setup lang="ts">
// One reference group of a sent prompt's bubble (SE-48, lib/sentPromptRefs):
// its label in the reader's language, then a chip per file, session or side
// chat. One item stands alone; several are listed with `- `, as the prompt
// lists them. File chips open the file like the bubble's other file links;
// session and side chat chips open where they live, on the desktop only (the
// phone controller shows them as plain chips).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { FileText, MessageSquare, MessagesSquare } from 'lucide-vue-next'
import { splitLineRef } from '@/lib/fileLinks'
import type { SentRefGroup, SentRunRef } from '@/lib/sentPromptRefs'
import { useStreamLogDesktop } from './streamLogDesktop'

const props = defineProps<{
  group: SentRefGroup
  /** The run whose log this is: a session chip looks its project up from it. */
  runId?: string | null
}>()
const emit = defineEmits<{ (e: 'open-file', path: string, line: number | null): void }>()

const { t } = useI18n()
const desktop = useStreamLogDesktop()

const label = computed(() => {
  if (props.group.kind === 'files') return t('run.attachFileLabel')
  return t(props.group.kind === 'sideChats' ? 'run.sessionDrop.sentSideChats' : 'run.sessionDrop.sentSessions')
})
const files = computed(() => (props.group.kind === 'files' ? props.group.paths.map((p) => ({ text: p, ...splitLineRef(p) })) : []))
const runs = computed<SentRunRef[]>(() => (props.group.kind === 'files' ? [] : props.group.refs))
const many = computed(() => files.value.length + runs.value.length > 1)

const chip = 'inline-flex max-w-full min-w-0 items-center gap-1 rounded border px-1.5 text-xs text-foreground'
</script>

<template>
  <div data-sent-refs class="whitespace-normal">
    <div>{{ label }}</div>
    <div v-for="f in files" :key="f.text" class="flex min-w-0 items-center gap-1">
      <span v-if="many" aria-hidden="true">-</span>
      <span
        :class="[chip, 'border-border bg-card font-mono cursor-pointer hover:bg-primary/10 hover:border-primary/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring']"
        :title="t('streamLog.openFile', { path: f.path })"
        :data-file-path="f.path"
        role="button"
        tabindex="0"
        @click="emit('open-file', f.path, f.line)"
        @keydown.enter.prevent="emit('open-file', f.path, f.line)"
      ><FileText class="h-3.5 w-3.5 shrink-0 text-muted-foreground" /><span class="min-w-0 truncate">{{ f.text }}</span></span>
    </div>
    <div v-for="r in runs" :key="r.runId" class="flex min-w-0 items-center gap-1">
      <span v-if="many" aria-hidden="true">-</span>
      <component
        :is="desktop ? 'button' : 'span'"
        :type="desktop ? 'button' : undefined"
        :class="[chip, 'border-primary/20 bg-primary/10', desktop && 'cursor-pointer hover:border-primary/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring']"
        :title="r.title"
        :data-run-ref="r.runId"
        @click="desktop?.openRunRef(r, runId ?? null)"
      >
        <component :is="r.sideChat ? MessagesSquare : MessageSquare" class="h-3.5 w-3.5 shrink-0 text-primary" aria-hidden="true" />
        <span class="min-w-0 truncate">{{ r.title }}</span>
      </component>
    </div>
  </div>
</template>
