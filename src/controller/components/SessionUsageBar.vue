<script setup lang="ts">
/**
 * Controller usage/context bar — mirrors the desktop context chip + result usage
 * badge, but standalone (no Pinia / appSettings): every value is derived on the
 * controller from the same stream events the desktop uses. Renders:
 *   • a context-window meter (tokens / limit, %; the tokens alone while Claude's limit
 *     is not measured, FU-55),
 *   • a per-turn usage badge (engine · tokens · cost),
 *   • the claude.ai 5-hour window hint when reported.
 */
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { codexReadingLabels, type CodexReading } from '@/lib/codexContext'
import { claudeSourceLabel, isMeasuredLimit, type ClaudeLimit } from '@/lib/claudeContext'
import { formatTokensShort } from '@/lib/contextLimits'
import type { RateLimitWindows } from '@/stores/liveRuns'
import type { UsageInfo } from '../runStore'

const props = defineProps<{
  /** Context-window occupancy in tokens (0 = nothing yet). */
  tokens: number
  codexReading: CodexReading | null
  /** Claude's limit: the window its engine reported, else the model-name estimate (not shown). */
  claudeLimit?: ClaudeLimit | null
  /** Model id from system.init. */
  model: string | null
  /** Engine id from the composer selection (`claude` | `codex`). */
  engine: string
  /** claude.ai subscription rate-limit windows, if reported. */
  rateLimit?: RateLimitWindows | null
  /** Latest turn's usage (tokens + cost). */
  usage?: UsageInfo | null
}>()

const { t } = useI18n()
const WARN_PERCENT = 80

const measured = computed(() => isMeasuredLimit(props.claudeLimit))
const limit = computed(() => isMeasuredLimit(props.claudeLimit) ? props.claudeLimit.limit : 0)
const claudeSource = computed(() => props.claudeLimit ? claudeSourceLabel(props.claudeLimit, t)
  : t('run.infoBar.context.unmeasured'))
const ratio = computed(() => (limit.value > 0 ? props.tokens / limit.value : 0))
const percent = computed(() => Math.min(100, Math.round(ratio.value * 100)))
const isWarn = computed(() => percent.value >= WARN_PERCENT)
const isOver = computed(() => ratio.value >= 1)

const barClass = computed(() =>
  isOver.value ? 'bg-destructive' : isWarn.value ? 'bg-warning' : 'bg-info/70',
)
const textClass = computed(() =>
  isOver.value ? 'text-destructive' : isWarn.value ? 'text-warning' : 'text-muted-foreground',
)

// claude.ai 5-hour usage window, shown as a secondary hint when available.
const fiveHourText = computed(() => {
  const w = props.rateLimit?.fiveHour
  if (!w || w.utilization == null) return ''
  let s = `5h ${Math.round(w.utilization)}%`
  if (w.resetsAt) {
    const ms = new Date(w.resetsAt).getTime() - Date.now()
    if (ms > 0) {
      const h = ms / 3_600_000
      const left = h >= 1 ? `${Math.round(h)}h` : `${Math.max(1, Math.round(ms / 60_000))}m`
      s += ` · ${t('controller.planBar.fiveHourResets', { left })}`
    }
  }
  return s
})

const codexLabels = computed(() => props.codexReading ? codexReadingLabels(props.codexReading, t) : null)
const codexTitle = computed(() => {
  if (!props.codexReading || !codexLabels.value) return ''
  const { stale, percent } = props.codexReading
  return [
    t(percent === null ? 'run.infoBar.context.partial' : 'run.infoBar.context.heading', codexLabels.value),
    codexLabels.value.source,
    stale ? t('run.infoBar.context.staleLine') : '',
    percent === null ? '' : t('run.infoBar.context.phoneWarnLine', { pct: WARN_PERCENT }),
  ].filter(Boolean).join(' · ')
})
const show = computed(() => !!props.codexReading || props.tokens > 0 || !!fiveHourText.value)
</script>

<template>
  <div
    v-if="show"
    class="flex items-center gap-2 px-3 py-1.5 text-2xs border-t border-border/60 bg-muted/20"
  >
    <!-- Context-window meter -->
    <div v-if="codexReading && codexLabels" class="flex min-w-0 flex-wrap items-center gap-x-2" :title="codexTitle" :aria-label="codexTitle">
      <span class="font-mono" :class="codexReading.stale ? 'text-muted-foreground' : {
        'text-warning': codexReading.level === 'warn', 'text-destructive': codexReading.level === 'over',
      }">{{ codexReading.stale ? '~' : '' }}{{ codexLabels.used }} / {{ codexLabels.limit }}</span>
      <template v-if="codexReading.percent !== null">
        <span class="relative h-1 w-12 shrink-0 rounded-full bg-muted overflow-hidden" :class="{ 'opacity-50': codexReading.stale }">
          <span class="absolute inset-y-0 left-0 rounded-full" :class="{
            'bg-destructive': codexReading.level === 'over', 'bg-warning': codexReading.level === 'warn', 'bg-info/70': codexReading.level === 'ok',
          }" :style="{ width: codexReading.percent + '%' }" />
        </span>
        <span class="font-mono tabular-nums" :class="{
          'text-warning': codexReading.level === 'warn', 'text-destructive': codexReading.level === 'over',
        }">{{ codexReading.percent }}%</span>
      </template>
      <span v-if="codexLabels.source" class="text-muted-foreground">{{ codexLabels.source }}</span>
      <span v-if="codexReading.stale" class="text-muted-foreground">{{ t('run.infoBar.context.staleLine') }}</span>
    </div>
    <template v-else-if="tokens > 0 && !measured">
      <span class="font-mono shrink-0 text-muted-foreground">{{ formatTokensShort(tokens) }}</span>
      <span class="shrink-0 text-muted-foreground">{{ claudeSource }}</span>
    </template>
    <template v-else-if="tokens > 0">
      <span class="font-mono shrink-0" :class="textClass">
        {{ formatTokensShort(tokens) }} / {{ formatTokensShort(limit) }}
      </span>
      <div class="relative h-1 flex-1 min-w-12 max-w-40 rounded-full bg-muted overflow-hidden">
        <div
          class="absolute inset-y-0 left-0 rounded-full transition-all"
          :class="barClass"
          :style="{ width: percent + '%' }"
        />
      </div>
      <span class="font-mono shrink-0 tabular-nums" :class="textClass">{{ percent }}%</span>
      <span v-if="claudeSource" class="shrink-0 text-muted-foreground">{{ claudeSource }}</span>
    </template>

    <!-- claude.ai 5-hour window -->
    <span
      v-if="fiveHourText"
      class="shrink-0 font-mono text-muted-foreground ml-auto"
      :title="t('controller.planBar.fiveHourTitle')"
    >{{ fiveHourText }}</span>
  </div>
</template>
