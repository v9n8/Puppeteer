<script setup lang="ts">
// The side chat panel (TU-09), right of the session: a hidden fork of it to ask
// something quick without adding to the session. Its turns render like the
// session's (StreamLog); the Quote button under each answer, and Quote on a
// selection, is "Bring back": a quote card in the main session's composer.
// State lives in useSideChat.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import { AlertTriangle, Hourglass, MessagesSquare, SendHorizontal, Square, SquarePlus, X } from 'lucide-vue-next'
import StreamLog from '@/components/StreamLog.vue'
import { Button, Spinner } from '@/components/ui'
import { useSelectionSurface } from '@/composables/useSelectionSurface'
import { draftAfterSend, sideChatCanSend, sideChatContextLine } from '@/lib/sideChat'
import ComposerModelPicker from './modelPicker/ComposerModelPicker.vue'
import { useRunSession } from './useRunSession'
import { useSideChat } from './useSideChat'
import { useSideChatPicker } from './useSideChatPicker'

const { t } = useI18n()
const { renderText, fileMatcher, fileExists, pathChecker, fileListVersion, openFile, project, currentRun } = useRunSession()
const { state, side, sideRunning, entries, contextLost, send, stop, hide, keep, bringBack } = useSideChat()
const { pickerProps, onModel, onEffort, onMode, onAccount } = useSideChatPicker()

const logEl = ref<HTMLElement | null>(null)
const inputEl = ref<HTMLTextAreaElement | null>(null)
const draft = ref('')

// Which session the side chat was forked from; follows a rename of it.
const contextText = computed(() => {
  const line = sideChatContextLine(currentRun.value?.title)
  return 'params' in line ? t(line.key, line.params) : t(line.key)
})

// Its own selection surface: Quote here brings the text back to the main composer.
useSelectionSurface({
  el: logEl,
  allow: { quote: true, translate: true, copyMd: true },
  runId: () => side.value?.id ?? null,
  quoteTarget: () => (side.value ? { label: t('run.sideChat.bringBack'), append: bringBack } : null),
})

// Enter and the button alike: nothing while a side turn runs or a send is in
// flight, and a message that did not go out comes back to the box.
async function submit() {
  const text = draft.value
  if (!sideChatCanSend({ hasSide: !!side.value, text, sending: !!state.value?.sending, sideRunning: sideRunning.value })) return
  draft.value = ''
  draft.value = draftAfterSend(text, await send(text), draft.value)
}

function onKeydown(e: KeyboardEvent) {
  if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return
  e.preventDefault()
  void submit()
}

function onOpenUrl(url: string) {
  openUrl(url).catch(() => { /* opener unavailable */ })
}

// The panel just opened or was shown again, or the menu asked for it: type here.
watch(() => state.value?.focusSeq, () => nextTick(() => inputEl.value?.focus()), { immediate: true })

// Follow the answer while it streams.
watch(() => entries.value.length, () => nextTick(() => logEl.value?.scrollTo({ top: logEl.value.scrollHeight })))
</script>

<template>
  <aside v-if="state?.visible" class="flex w-[380px] shrink-0 flex-col border-l border-border bg-card" :aria-label="t('run.sideChat.title')">
    <div class="flex h-12 shrink-0 items-center gap-1 border-b border-border px-3">
      <MessagesSquare class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="flex-1 truncate text-xs font-semibold">{{ t('run.sideChat.title') }}</span>
      <Button
        v-if="side"
        variant="ghost"
        size="icon-sm"
        :title="t('run.sideChat.keepTip')"
        :aria-label="t('run.sideChat.keep')"
        @click="keep"
      >
        <SquarePlus class="h-3.5 w-3.5" />
      </Button>
      <Button variant="ghost" size="icon-sm" :title="t('run.sideChat.close')" :aria-label="t('run.sideChat.close')" @click="hide">
        <X class="h-3.5 w-3.5" />
      </Button>
    </div>

    <!-- Fixed above the log, so it stays in view while the turns scroll. -->
    <div class="shrink-0 border-b border-border px-3 py-1.5 text-xs">
      <p class="truncate text-muted-foreground" :title="contextText">{{ contextText }}</p>
      <p v-if="contextLost" role="status" class="mt-1 flex gap-1.5 text-warning">
        <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0" />{{ t('run.sideChat.noConversation') }}
      </p>
    </div>

    <div ref="logEl" class="min-h-0 flex-1 overflow-y-auto px-2 py-2">
      <p v-if="state.phase === 'wait' || state.held" class="flex items-center gap-1.5 px-1 py-2 text-xs text-muted-foreground">
        <Hourglass class="h-3.5 w-3.5 shrink-0" />{{ t('run.sideChat.waiting') }}
      </p>
      <p v-else-if="state.phase === 'opening'" class="flex items-center gap-1.5 px-1 py-2 text-xs text-muted-foreground">
        <Spinner size="xs" class="shrink-0" />{{ t('run.sideChat.opening') }}
      </p>
      <p v-else-if="state.phase === 'error'" class="px-1 py-2 text-xs text-destructive">{{ state.error }}</p>
      <p v-else-if="!entries.length" class="px-1 py-2 text-xs text-muted-foreground">{{ t('run.sideChat.empty') }}</p>
      <StreamLog
        v-if="side && entries.length"
        :entries="entries"
        :run-id="side.id"
        :running="sideRunning"
        :render-text="renderText"
        :file-matcher="fileMatcher"
        :file-exists="fileExists"
        :file-list-version="fileListVersion"
        :path-checker="pathChecker"
        :project-path="project?.path"
        group-steps
        @open-file="openFile"
        @open-url="onOpenUrl"
      />
    </div>

    <div class="shrink-0 border-t border-border p-2">
      <textarea
        ref="inputEl"
        v-model="draft"
        rows="3"
        class="w-full resize-none rounded-md border border-input bg-background px-2 py-1.5 text-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :placeholder="t('run.sideChat.placeholder')"
        :disabled="!side"
        @keydown="onKeydown"
      />
      <div class="mt-1.5 flex items-center gap-1.5">
        <ComposerModelPicker
          v-bind="pickerProps"
          side-chat
          align="right"
          @select-model="onModel"
          @select-effort="onEffort"
          @select-account="onAccount"
          @select-mode="onMode"
        />
        <span class="flex-1" />
        <Button v-if="sideRunning" variant="outline" size="sm" @click="stop">
          <Square class="h-3.5 w-3.5" />{{ t('run.sideChat.stop') }}
        </Button>
        <Button v-else size="sm" :disabled="!side || state.sending || !draft.trim()" @click="submit">
          <SendHorizontal class="h-3.5 w-3.5" />{{ t('run.sideChat.send') }}
        </Button>
      </div>
    </div>
  </aside>
</template>
