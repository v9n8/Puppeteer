<script setup lang="ts">
// A failed turn in the stream log: its `result`, or an `error` line (stderr).
// Named in plain words by lib/turnFailure; the raw text, stack included, stays
// one click away under "Technical details". A turn the user or the app cut
// short is no failure: its mark carries the numbers (lib/turnFailureRows), or,
// with no mark, the same grey line stands in for it.
import { computed, onBeforeUnmount, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, Check, CircleStop, Copy, XCircle } from 'lucide-vue-next'
import type { StreamEntry } from '@/lib/streamEvents'
import type { TurnCut, TurnCutReason } from '@/lib/turnCut'
import { describeTurnFailure, sdkErrorResultText, splitStack } from '@/lib/turnFailure'
import { backendErrorText } from '@/lib/backendError'
import { formatDuration, formatTokens } from '@/lib/turnFailureRows'
import { useToast } from '@/composables/useToast'
import { useStreamLogDesktop } from '@/components/streamLogDesktop'
import TurnCutMark from './TurnCutMark.vue'

const props = defineProps<{
  entry: Extract<StreamEntry, { kind: 'result' }> | Extract<StreamEntry, { kind: 'error' }>
  /** The reason of the turn's `turn_cut` mark; null / absent = the turn has none. */
  cut?: TurnCutReason | null
}>()
const { t } = useI18n()
const { toast } = useToast()
// The phone controller has no Settings to open: null there, so no button.
const desktop = useStreamLogDesktop()

const NO_CUT: TurnCut = { reason: '', at: '' }

const result = computed(() => (props.entry.kind === 'result' ? props.entry : null))
const parts = computed(() => splitStack(props.entry.text))
const view = computed(() =>
  result.value
    ? describeTurnFailure({ text: result.value.text, cut: props.cut, errorCode: result.value.error_code })
    : describeTurnFailure({ text: parts.value.head }),
)
// An error line keeps its own words unless they name a known failure; of the
// SDK's wrapper around a failed result, only what failed.
const errorTitle = computed(() =>
  view.value.kind === 'unknown' ? sdkErrorResultText(parts.value.head) ?? parts.value.head : t(view.value.titleKey),
)
const details = computed(() => {
  if (result.value) return view.value.detail
  return errorTitle.value !== parts.value.head || parts.value.stack ? props.entry.text : ''
})

const copied = ref(false)
let copiedTimer: ReturnType<typeof setTimeout> | null = null
async function copyDetails() {
  try {
    await navigator.clipboard.writeText(details.value)
  } catch (e) {
    toast.error(t('common.copyFailed'), undefined, undefined, backendErrorText(e, t))
    return
  }
  copied.value = true
  if (copiedTimer) clearTimeout(copiedTimer)
  copiedTimer = setTimeout(() => (copied.value = false), 1500)
}
onBeforeUnmount(() => {
  if (copiedTimer) clearTimeout(copiedTimer)
})
</script>

<template>
  <TurnCutMark v-if="result && cut == null && view.tone === 'stopped'" :cut="NO_CUT" :stats="result" />
  <!-- A result paired with its turn's mark renders nothing: the mark shows its numbers. -->
  <div
    v-else-if="!result || cut == null"
    :class="result ? 'mt-2 rounded-md border p-3 border-destructive/30 bg-destructive/5' : 'flex flex-col gap-1'"
  >
    <div v-if="result" class="flex items-center gap-2">
      <XCircle class="h-4 w-4 text-destructive" />
      <span class="text-xs font-medium text-destructive">{{ t(view.titleKey) }}</span>
      <div class="ml-auto flex items-center gap-3 text-2xs font-mono text-muted-foreground">
        <span v-if="result.duration_ms">{{ formatDuration(result.duration_ms) }}</span>
        <span v-if="result.num_turns">{{ t('streamLog.turns', { count: result.num_turns }) }}</span>
        <span v-if="result.total_tokens">{{ t('streamLog.tokensSuffix', { tokens: formatTokens(result.total_tokens) }) }}</span>
        <span v-if="result.cost_usd" :title="result.cost_estimated ? t('streamLog.estimatedCost') : undefined">{{ result.cost_estimated ? '~' : '' }}${{ result.cost_usd.toFixed(4) }}</span>
      </div>
    </div>
    <!-- A line that only says the turn was stopped is muted, like the mark. -->
    <div v-else-if="view.tone === 'stopped'" class="flex items-start gap-2 text-xs text-muted-foreground">
      <CircleStop class="h-3 w-3 mt-0.5 shrink-0" aria-hidden="true" />
      <span class="min-w-0 whitespace-pre-wrap break-all">{{ errorTitle }}</span>
    </div>
    <div v-else class="flex items-start gap-2 text-xs font-mono text-warning">
      <AlertTriangle class="h-3 w-3 mt-0.5 shrink-0" />
      <span class="min-w-0 whitespace-pre-wrap break-all">{{ errorTitle }}</span>
    </div>
    <p v-if="result && view.hintKey" class="mt-2 text-xs text-foreground/70">{{ t(view.hintKey) }}</p>
    <div v-if="desktop && view.kind === 'not_signed_in'" :class="{ 'mt-2': result }">
      <component :is="desktop.OpenAccountsButton" />
    </div>
    <details v-if="details" class="rounded-md bg-foreground/5 border border-border" :class="{ 'mt-2': result }">
      <summary class="px-3 py-2 text-xs text-muted-foreground cursor-pointer select-none">{{ t('streamLog.failure.details') }}</summary>
      <div class="flex items-start gap-1 px-3 pb-2">
        <pre class="min-w-0 flex-1 text-2xs font-mono text-foreground/70 whitespace-pre-wrap break-words max-h-80 overflow-auto">{{ details }}</pre>
        <button
          type="button"
          class="inline-flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded text-muted-foreground hover:bg-accent hover:text-foreground focus:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :title="copied ? t('common.copied') : t('streamLog.failure.copyDetails')"
          :aria-label="copied ? t('common.copied') : t('streamLog.failure.copyDetails')"
          @click="copyDetails"
        >
          <component :is="copied ? Check : Copy" class="h-3.5 w-3.5" />
        </button>
      </div>
    </details>
  </div>
</template>
