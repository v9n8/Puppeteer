<script setup lang="ts">
// Context chip of the session info bar (V3-16): a small bar and "82k/200k" (the
// number goes when the info bar is narrower than 22rem, for Codex too while a
// percent bar shows). The popover shows the same
// bar with its warning threshold and "Compact context", which sends /compact. The
// bar turns warning colour from the warn percent and destructive once the window is full.
// After /compact, until a reply measures again, the figure is dimmed with a
// "~" and the popover says it is re-measuring (RT-09).
// Without a percent (a Codex reading with an unknown operand) there is no bar, so
// the number stays when narrow.
// Claude divides by the window its engine reported, or a manual override; before one
// it shows only the tokens used and says the limit is not measured (FU-55). A session
// synced from the CLI offers no compact: it only takes prompts through a fork.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { FoldVertical } from 'lucide-vue-next'
import { DropdownMenu, DropdownItem } from '@/components/ui'
import { formatTokensShort } from '@/lib/contextLimits'
import { claudeSourceLabel, isMeasuredLimit } from '@/lib/claudeContext'
import { codexReadingLabels } from '@/lib/codexContext'
import { contextLevel } from '@/lib/sessionInfoBar'
import { isMirroredRun } from '@/lib/mirroredSession'
import { useAppSettingsStore } from '@/stores/appSettings'
import { INFO_CHIP } from './infoBarStyle'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const appSettings = useAppSettingsStore()
const {
  contextTokens, contextStale, claudeLimit, codexReading, currentStatus, currentRun,
  sendSlashCommand, sendingFollowUp, editingMessage,
} = useRunSession()

const warnPercent = computed(() => {
  const v = Number(appSettings.settings?.context_warn_percent)
  return Number.isFinite(v) && v > 0 ? v : 80
})
const limit = computed(() => {
  const claude = claudeLimit.value
  return isMeasuredLimit(claude) ? claude.limit : 0
})
// A Claude reading with no limit to divide by: the tokens alone.
const unmeasured = computed(() => !codexReading.value && limit.value <= 0)
const rawPercent = computed(() => (limit.value > 0 ? (contextTokens.value / limit.value) * 100 : 0))
const percent = computed(() => codexReading.value
  ? codexReading.value.percent : unmeasured.value ? null : Math.min(100, Math.round(rawPercent.value)))
const stale = computed(() => codexReading.value?.stale ?? contextStale.value)
const canCompact = computed(() => currentStatus.value !== 'fetched' && !sendingFollowUp.value && !editingMessage.value)
const showCompact = computed(() => currentStatus.value !== 'fetched' && !isMirroredRun(currentRun.value))
// From the raw ratio: 99.6% rounds to 100 but the window is not full yet.
const level = computed(() => codexReading.value ? codexReading.value.level : contextLevel(rawPercent.value, warnPercent.value))
const barClass = computed(() =>
  level.value === 'over' ? 'bg-destructive' : level.value === 'warn' ? 'bg-warning' : 'bg-primary/70',
)
const textClass = computed(() =>
  level.value === 'over' ? 'text-destructive' : level.value === 'warn' ? 'text-warning' : '',
)
const labels = computed(() => codexReading.value ? codexReadingLabels(codexReading.value, t) : ({
  source: claudeLimit.value ? claudeSourceLabel(claudeLimit.value, t) : '',
  used: formatTokensShort(contextTokens.value),
  limit: formatTokensShort(limit.value),
  pct: percent.value,
}))
const heading = computed(() => t(unmeasured.value ? 'run.infoBar.context.usedOnly'
  : percent.value === null ? 'run.infoBar.context.partial' : 'run.infoBar.context.heading', labels.value))
const title = computed(() => {
  if (unmeasured.value) return [heading.value, labels.value.source, stale.value ? t('run.infoBar.context.staleLine') : ''].filter(Boolean).join(' · ')
  if (!codexReading.value) {
    const title = t(stale.value ? 'run.infoBar.context.titleStale' : 'run.infoBar.context.title', labels.value)
    return [title, labels.value.source].filter(Boolean).join(' · ')
  }
  return [heading.value, labels.value.source, stale.value ? t('run.infoBar.context.staleLine') : ''].filter(Boolean).join(' · ')
})
</script>

<template>
  <DropdownMenu v-if="codexReading || contextTokens > 0" align="right" prefer="above">
    <template #trigger="{ open }">
      <button
        type="button"
        :class="INFO_CHIP"
        :title="title"
        :aria-label="title"
        aria-haspopup="menu"
        :aria-expanded="open"
      >
        <span v-if="percent !== null" class="relative h-1 w-12 shrink-0 overflow-hidden rounded-full bg-muted" :class="{ 'opacity-50': stale }">
          <span class="absolute inset-y-0 left-0 rounded-full transition-all" :class="barClass" :style="{ width: percent + '%' }" />
        </span>
        <span class="font-mono tabular-nums" :class="[percent !== null && '@max-[22rem]/infobar:hidden', stale ? 'text-muted-foreground' : textClass]">{{ stale ? '~' : '' }}{{ labels.used }}<template v-if="!unmeasured">/{{ labels.limit }}</template></span>
      </button>
    </template>
    <div class="w-[19rem]">
      <div class="flex flex-col gap-2 p-3" @click.stop>
        <p class="m-0 text-sm font-semibold">{{ heading }}</p>
        <span v-if="percent !== null" class="relative block h-1.5 w-full overflow-hidden rounded-full bg-muted" :class="{ 'opacity-50': stale }">
          <span class="absolute inset-y-0 left-0 rounded-full" :class="barClass" :style="{ width: percent + '%' }" />
        </span>
        <p v-if="labels.source" class="m-0 text-2xs text-muted-foreground">{{ labels.source }}</p>
        <p v-if="stale" class="m-0 text-2xs text-muted-foreground">{{ t('run.infoBar.context.staleLine') }}</p>
        <p v-if="percent !== null" class="m-0 text-2xs text-muted-foreground">{{ t('run.infoBar.context.warnLine', { pct: warnPercent }) }}</p>
      </div>
      <div v-if="showCompact" class="border-t border-border pt-1">
        <DropdownItem :disabled="!canCompact" :title="t('run.infoBar.context.compactHint')" @click="canCompact && sendSlashCommand('/compact')">
          <FoldVertical class="h-3.5 w-3.5 shrink-0" />
          <span class="min-w-0 flex-1">{{ t('run.statusBar.compact') }}</span>
        </DropdownItem>
      </div>
    </div>
  </DropdownMenu>
</template>
