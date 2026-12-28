<script setup lang="ts">
// A local slash command the user ran (`/compact`, `/usage`…): a slim centred
// marker with its output under it (UR-16). One line of output stays slim: it
// folds to 3 lines and breaks anywhere, so it never makes the log scroll
// sideways; a click shows it all. Two or more lines (`/usage`'s table) are a
// left-aligned mono block at log width, so the columns line up: it folds at
// FOLD_LINES lines and copies its text. `stdoutMore` (`/compact`'s hook report)
// shows only once opened.
import { computed, onBeforeUnmount, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, ChevronRight, Copy, Terminal } from 'lucide-vue-next'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'

const props = defineProps<{ name: string; args?: string; stdout?: string; stdoutMore?: string }>()
const { t } = useI18n()
const { toast } = useToast()

const FOLD_LINES = 8

const expanded = ref(false)
// Folded by logical lines, not a CSS clamp: the toggle shows only when there is more to see.
const lines = computed(() => (props.stdout ?? '').split('\n'))
const isBlock = computed(() => lines.value.length > 1)
const foldable = computed(() => lines.value.length > FOLD_LINES || !!props.stdoutMore)
const shown = computed(() =>
  expanded.value || lines.value.length <= FOLD_LINES ? props.stdout : lines.value.slice(0, FOLD_LINES).join('\n'),
)

const copied = ref(false)
let copiedTimer: ReturnType<typeof setTimeout> | null = null
// The whole output even while folded; the hook report only once it is shown.
async function copyOutput() {
  try {
    await navigator.clipboard.writeText([props.stdout, expanded.value ? props.stdoutMore : ''].filter(Boolean).join('\n'))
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
  <div class="my-1.5 flex min-w-0 flex-col items-center gap-1">
    <div
      v-if="name"
      class="inline-flex max-w-full items-center gap-1.5 rounded-full bg-muted/60 border border-border px-2.5 py-1 text-2xs"
    >
      <Terminal class="h-3 w-3 shrink-0 text-foreground/50" />
      <span class="shrink-0 font-mono font-medium text-foreground/75">{{ name }}</span>
      <span v-if="args" class="min-w-0 truncate font-mono text-muted-foreground" :title="args">{{ args }}</span>
    </div>
    <!-- role=button, not <button>: WebKit won't line-clamp a button. -->
    <div
      v-if="stdout && !isBlock"
      role="button"
      tabindex="0"
      class="max-w-full cursor-pointer whitespace-pre-wrap break-all text-2xs font-mono text-muted-foreground hover:text-foreground transition-colors"
      :class="{ 'line-clamp-3': !expanded }"
      :title="expanded ? t('streamLog.hideOutput') : t('streamLog.showOutput')"
      :aria-expanded="expanded"
      @click="expanded = !expanded"
      @keydown.enter.prevent="expanded = !expanded"
    >{{ stdout }}<ChevronRight
        v-if="stdoutMore"
        class="ml-0.5 inline h-3 w-3 align-[-2px] transition-transform"
        :class="{ 'rotate-90': expanded }"
      /></div>
    <div
      v-if="stdoutMore && expanded && !isBlock"
      class="max-w-full whitespace-pre-wrap break-all text-2xs font-mono text-muted-foreground"
    >{{ stdoutMore }}</div>
    <!-- self-stretch: the root centres the slim mark; the block takes the log's width. -->
    <div v-if="isBlock" class="relative w-full self-stretch rounded-md border border-border bg-muted/40 px-3 py-2">
      <div class="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere] pr-7 font-mono text-xs text-foreground/75">{{ shown }}</div>
      <div
        v-if="stdoutMore && expanded"
        class="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere] pr-7 font-mono text-xs text-foreground/75"
      >{{ stdoutMore }}</div>
      <button
        type="button"
        class="absolute right-1.5 top-1.5 inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded text-muted-foreground hover:bg-accent hover:text-foreground focus:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :title="copied ? t('common.copied') : t('common.copy')"
        :aria-label="copied ? t('common.copied') : t('common.copy')"
        @click="copyOutput"
      >
        <component :is="copied ? Check : Copy" class="h-3.5 w-3.5" />
      </button>
      <button
        v-if="foldable"
        type="button"
        class="mt-1 cursor-pointer text-2xs text-muted-foreground hover:text-foreground"
        :aria-expanded="expanded"
        @click="expanded = !expanded"
      >{{ expanded ? t('streamLog.hideOutput') : t('streamLog.showOutput') }}</button>
    </div>
  </div>
</template>
