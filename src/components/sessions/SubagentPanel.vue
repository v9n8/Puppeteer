<script setup lang="ts">
// The agents panel's sub-agent section (UX-111): one row per sub-agent of the
// run on screen (lib/subagentList, running first), or the detail of the one
// clicked (SubagentDetail). `collapsed` is the panel's rail: a Bot icon per
// sub-agent — not a dot like a worker's — whose click opens the panel on it.
// State lives in useRunSubagents.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Bot, Square } from 'lucide-vue-next'
import { Spinner } from '@/components/ui'
import { elapsedLabel } from '@/lib/backgroundTasks'
import { formatActivityDuration } from '@/lib/turnActivity'
import { formatRunningDuration } from '@/lib/runningDuration'
import { formatTokensShort } from '@/lib/contextLimits'
import { isActive, type SubagentRow, type SubagentState } from '@/lib/subagentList'
import { tierLabel } from '@/lib/subagentModel'
import SubagentStateIcon from './SubagentStateIcon.vue'
import SubagentDetail from './SubagentDetail.vue'
import { useRunSession } from './useRunSession'

defineProps<{ collapsed?: boolean }>()
const { t } = useI18n()
const { subagents, openSubagent, showSubagent, stoppingSubagents, stopSubagent, subagentNow } = useRunSession()

const countText = computed(() => {
  const count = (state: SubagentState) => subagents.value.filter((r) => r.state === state).length
  const [running, quiet] = [count('running'), count('stale')]
  const parts = []
  if (running) parts.push(t('agents.running', { n: running }))
  if (quiet) parts.push(t('agents.quiet', { n: quiet }))
  if (subagents.value.length > running + quiet) parts.push(t('agents.finished', { n: subagents.value.length - running - quiet }))
  return parts.join(' · ')
})

const typeOf = (r: SubagentRow) => r.type || t('streamLog.agent')
function timeOf(r: SubagentRow): string {
  if (isActive(r.state) && r.startedAt !== undefined) return elapsedLabel(r.startedAt, subagentNow.value)
  if (!r.durationMs) return ''
  // An active row without a call start shows the time it reported, still running.
  return isActive(r.state) ? formatRunningDuration(r.durationMs) : formatActivityDuration(r.durationMs)
}
// Line 2: what it is doing — the model's summary, else its latest tool and tool count;
// quiet for a while, how long first.
function doingLine(r: SubagentRow): string {
  const quiet = r.quietMs ? t('agents.quietFor', { time: formatRunningDuration(r.quietMs) }) : ''
  if (!r.doing) return quiet
  const doing = r.doing.isSummary || !r.toolUses ? r.doing.text : `${r.doing.text} · ${t('streamLog.taskTools', r.toolUses)}`
  return quiet ? `${quiet} · ${doing}` : doing
}
function metaOf(r: SubagentRow): string {
  const parts: string[] = []
  if (r.card !== undefined) parts.push(t('streamLog.activity.steps', r.steps))
  if (r.tokens) parts.push(t('streamLog.tokensSuffix', { tokens: formatTokensShort(r.tokens) }))
  const tier = tierLabel(r)
  if (tier) parts.push(tier)
  return parts.join(' · ')
}
const canStop = (r: SubagentRow) => r.background && isActive(r.state) && !!r.taskId
const RAIL_CLASS: Record<SubagentState, string> = {
  running: 'text-info animate-pulse',
  stale: 'text-warning',
  done: 'text-success/80',
  error: 'text-destructive',
  stopped: 'text-foreground/35',
}
const railTitle = (r: SubagentRow) =>
  t('agents.railItem', { type: typeOf(r), description: r.description, state: t(`agents.state.${r.state}`) })
</script>

<template>
  <div v-if="collapsed" class="flex min-h-0 flex-col items-center gap-1 overflow-y-auto border-t border-border/40 py-1.5">
    <button
      v-for="r in subagents"
      :key="r.key"
      type="button"
      class="flex h-6 w-6 shrink-0 items-center justify-center rounded transition-colors cursor-pointer hover:bg-accent focus:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      :title="railTitle(r)"
      :aria-label="railTitle(r)"
      @click="showSubagent(r.key)"
    >
      <Bot class="h-3.5 w-3.5" :class="RAIL_CLASS[r.state]" />
    </button>
  </div>

  <section v-else class="flex min-h-0 flex-1 flex-col">
    <div class="flex h-7 shrink-0 items-center gap-1.5 border-b border-border/40 px-3 text-2xs">
      <Bot class="h-3 w-3 shrink-0 text-foreground/40" />
      <span class="font-medium uppercase tracking-wide text-muted-foreground">{{ t('agents.subagents') }}</span>
      <span class="ml-auto truncate text-muted-foreground">{{ countText }}</span>
    </div>
    <SubagentDetail v-if="openSubagent" :row="openSubagent" @back="showSubagent(null)" />
    <ul v-else class="min-h-0 flex-1 overflow-y-auto">
      <li v-for="r in subagents" :key="r.key" class="border-b border-border/30 transition-colors hover:bg-accent/40">
        <button
          type="button"
          class="flex w-full min-w-0 flex-col gap-0.5 px-3 pt-1.5 text-left cursor-pointer"
          :class="{ 'pb-1.5': !metaOf(r) && !r.background }"
          :title="t('agents.openDetail')"
          @click="showSubagent(r.key)"
        >
          <span class="flex min-w-0 items-center gap-1.5 text-xs">
            <SubagentStateIcon :state="r.state" />
            <span class="shrink-0 font-mono font-semibold text-foreground/80">{{ typeOf(r) }}</span>
            <span class="min-w-0 flex-1 truncate text-muted-foreground">{{ r.description }}</span>
            <span v-if="timeOf(r)" class="shrink-0 font-mono text-2xs tabular-nums text-muted-foreground">{{ timeOf(r) }}</span>
          </span>
          <span v-if="doingLine(r)" class="truncate pl-[18px] text-2xs" :class="r.quietMs ? 'text-warning' : 'text-muted-foreground'" :title="r.doing?.text">{{ doingLine(r) }}</span>
        </button>
        <div v-if="metaOf(r) || r.background" class="flex min-w-0 items-center gap-1.5 pb-1.5 pl-[30px] pr-3 text-2xs text-muted-foreground">
          <span class="min-w-0 truncate">{{ metaOf(r) }}</span>
          <span v-if="r.background" class="shrink-0 rounded border border-border px-1 leading-4" :title="t('agents.backgroundTitle')">{{ t('agents.background') }}</span>
          <button
            v-if="canStop(r)"
            type="button"
            class="ml-auto inline-flex h-5 shrink-0 cursor-pointer items-center gap-1 rounded border border-border px-1.5 text-foreground/80 hover:bg-muted disabled:cursor-default disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            :disabled="stoppingSubagents.has(r.taskId!)"
            :title="t('run.turnStatus.stopTaskTitle')"
            @click="stopSubagent(r.taskId!)"
          >
            <Spinner v-if="stoppingSubagents.has(r.taskId!)" size="xs" />
            <Square v-else class="h-2.5 w-2.5" fill="currentColor" />
            {{ t('run.turnStatus.stopTask') }}
          </button>
        </div>
      </li>
    </ul>
  </section>
</template>
