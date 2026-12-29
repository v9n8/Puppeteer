<script setup lang="ts">
// The tool cards of the run log (components/StreamLog.vue) other than Bash and
// Edit (StreamBashEditCard): Agent, question, todos, tasks, tool search, web,
// plan, MCP and any other tool. They read only their props and emit, so the
// log's v-memo still decides when a card renders; a running card's own 1 s
// clock (useRunningClock) re-renders only that card.
import { useI18n } from 'vue-i18n'
import {
  ChevronRight, CheckCircle2, XCircle, Search, Globe, ListTodo, Bot, MessageCircleQuestion, Circle, CircleDot, ClipboardList, Server,
} from 'lucide-vue-next'
import type { StreamEntry } from '@/lib/streamEvents'
import type { PathChecker } from '@/lib/fileLinks'
import { taskDoing } from '@/lib/taskActivity'
import { vMermaid } from '@/lib/mermaid'
import { vCopyCode } from '@/lib/copyCode'
import { formatActivityDuration } from '@/lib/turnActivity'
import { formatRunningDuration, subtitleShowsDuration, toolTicks } from '@/lib/runningDuration'
import { formatTokens } from '@/lib/turnFailureRows'
import { isAgentToolName as isAgentTool, latestSubagentTool } from '@/lib/subagentGroups'
import { agentTierLabel } from '@/lib/subagentModel'
import { isBackgroundCall, runningElapsedMs } from '@/lib/subagentList'
import { isTaskCardTool } from '@/lib/taskToolCard'
import { isTodoTool, todoItems, todoStats } from '@/lib/todoWriteCard'
import {
  agentInfo, askQuestions, asObj, asStr, fileTarget, isAskUserTool, isMcpTool, isPlanTool, isToolSearchTool, isWebTool,
  mcpRawParts, mcpServerLabel, mcpSummary, planContent, prettyInput, previewInput, titleCaseWords, toolSearchQuery,
} from '@/lib/streamLogTools'
import { useFileLinks } from '@/composables/useStreamLogLinks'
import SubagentGroup from './SubagentGroup.vue'
import TaskToolCard from './TaskToolCard.vue'
import ToolResultImages from './ToolResultImages.vue'
import { toolStyle, useRunningText } from './streamToolLook'
import { useRunningClock } from './useRunningClock'

const props = defineProps<{
  entry: Extract<StreamEntry, { kind: 'tool' }>
  /** The entry's index in the log: the agents panel finds an Agent card by it. */
  at: number
  /** The run is live: a running tool card (and a foreground Agent card) counts its time up. */
  running?: boolean
  open?: boolean
  entries: StreamEntry[]
  /** An Agent card's sub-agent entries (lib/subagentGroups), and those holding a ⌘F hit. */
  children?: number[]
  findRows?: number[]
  runId?: string | null
  renderText: (md: string, skipCache?: boolean) => string
  /** Not read here: the log's memo deps for markdown-it loading and the file list reloading, so the card re-renders and re-links. */
  renderSample: string
  fileListVersion?: number
  fileMatcher?: (raw: string) => string | null
  pathChecker?: PathChecker
  fileExists?: (path: string) => Promise<boolean>
}>()

const emit = defineEmits<{
  (e: 'toggle'): void
  (e: 'open-file', path: string, line?: number | null): void
  (e: 'open-url', url: string): void
}>()

const { t } = useI18n()
const runningText = useRunningText()
const { vFileLinks, onProseClick } = useFileLinks(props, emit)

function mcpActionLabel(entry: Extract<StreamEntry, { kind: 'tool' }>): string {
  if (entry.displayName) return entry.displayName
  const inputTool = asStr(asObj(entry.input).toolName)
  const rawAction = inputTool || mcpRawParts(entry.name).action
  return rawAction ? titleCaseWords(rawAction) : t('streamLog.mcpRequest')
}

// A running foreground sub-agent's last progress freezes while it sits in one
// tool call, so its card counts from the call start instead (as the agents panel).
const agentTicks = () => !!props.running && isAgentTool(props.entry.name) && !props.entry.result
  && !!props.entry.task && !props.entry.task.done && !isBackgroundCall(props.entry)
// Any other unfinished call of a live run counts up from its start mark too;
// one clock per card serves both.
const now = useRunningClock(() => agentTicks() || toolTicks(props.entry, !!props.running))

function taskProgressText(entry: Extract<StreamEntry, { kind: 'tool' }>): string {
  const task = entry.task
  if (!task) return ''
  const parts: string[] = []
  if (task.toolUses) parts.push(t('streamLog.taskTools', task.toolUses))
  if (task.tokens) parts.push(t('streamLog.tokensSuffix', { tokens: formatTokens(task.tokens) }))
  const ms = agentTicks() ? runningElapsedMs(entry, now.value) : task.durationMs
  // Still running (ticking or not, e.g. a background agent): the running style.
  if (ms && subtitleShowsDuration(entry, !!props.running)) parts.push(!task.done && !entry.result ? formatRunningDuration(ms) : formatActivityDuration(ms))
  const doing = taskDoing(task)
  if (doing) parts.push(doing.text)
  return parts.join(' · ')
}
</script>

<template>
  <!-- Sub-agent (Task): goal in header, report as markdown. -->
  <div
    v-if="entry.kind === 'tool' && isAgentTool(entry.name)"
    :data-agent-card="at"
    class="tool-card"
    :class="entry.result?.is_error ? 'border-border border-l-destructive/70' : ['border-border', toolStyle(entry.name).barClass]"
  >
    <button class="w-full flex items-center gap-2 px-3 py-1.5 text-left hover:bg-foreground/[0.07] transition-colors cursor-pointer" :aria-expanded="!!open" @click="emit('toggle')">
      <ChevronRight class="h-3 w-3 text-foreground/40 transition-transform shrink-0" :class="{ 'rotate-90': open }" />
      <Bot class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ agentInfo(entry.input).subagent || t('streamLog.agent') }}</span>
      <span v-if="agentTierLabel(entry)" class="text-2xs font-mono shrink-0 text-muted-foreground">{{ agentTierLabel(entry) }}</span>
      <span class="text-2xs text-muted-foreground truncate">{{ agentInfo(entry.input).description }}</span>
      <span
        v-if="entry.task && taskProgressText(entry)"
        class="text-2xs font-mono tabular-nums text-muted-foreground truncate"
        :class="{ 'animate-pulse': !entry.task.done }"
        :title="entry.task.summary"
      >{{ taskProgressText(entry) }}</span>
      <span v-else-if="!entry.result && latestSubagentTool(entries, children)" class="text-2xs font-mono text-muted-foreground truncate animate-pulse">{{ latestSubagentTool(entries, children) }}</span>
      <span v-if="entry.result?.is_error" class="ml-auto text-2xs text-destructive shrink-0 flex items-center gap-0.5"><XCircle class="h-3 w-3" />{{ t('streamLog.error') }}</span>
      <span v-else-if="entry.result" class="ml-auto text-2xs text-success shrink-0 flex items-center gap-0.5"><CheckCircle2 class="h-3 w-3" /></span>
      <span v-else class="ml-auto text-2xs text-warning animate-pulse shrink-0">{{ runningText(entry, t('streamLog.running'), !!running, now) }}</span>
    </button>
    <div v-if="open || findRows" class="border-t border-border">
      <div v-if="agentInfo(entry.input).prompt" class="px-3 py-2 bg-black/20 dark:bg-black/25">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">{{ t('streamLog.task') }}</div>
        <pre class="text-2xs font-mono text-foreground/70 whitespace-pre-wrap break-words max-h-60 overflow-auto">{{ agentInfo(entry.input).prompt }}</pre>
      </div>
      <SubagentGroup v-if="children" :entries="entries" :children="children!" :tool-style="toolStyle" :find-rows="findRows" />
      <div v-if="entry.result" class="px-3 py-2 border-t border-border">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">{{ entry.result.is_error ? t('streamLog.error') : t('streamLog.result') }}</div>
        <div
          v-if="!entry.result.is_error"
          v-file-links v-mermaid v-copy-code
          v-html="renderText(entry.result.content)"
          class="markdown-output text-sm leading-relaxed text-foreground"
          @click="onProseClick"
        />
        <pre v-else class="text-2xs font-mono text-destructive whitespace-pre-wrap break-words max-h-96 overflow-auto">{{ entry.result.content }}</pre>
      </div>
    </div>
  </div>

  <!-- AskUserQuestion: questions + options, and the user's answer. -->
  <div
    v-else-if="entry.kind === 'tool' && isAskUserTool(entry.name)"
    class="tool-card"
    :class="entry.result?.is_error ? 'border-border border-l-destructive/70' : ['border-border', toolStyle(entry.name).barClass]"
  >
    <button class="w-full flex items-center gap-2 px-3 py-1.5 text-left hover:bg-foreground/[0.07] transition-colors cursor-pointer" :aria-expanded="!!open" @click="emit('toggle')">
      <ChevronRight class="h-3 w-3 text-foreground/40 transition-transform shrink-0" :class="{ 'rotate-90': open }" />
      <MessageCircleQuestion class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ t('streamLog.question') }}</span>
      <span class="text-2xs text-muted-foreground truncate">{{ askQuestions(entry.input)[0]?.question }}</span>
      <span v-if="entry.result" class="ml-auto text-2xs text-success shrink-0 flex items-center gap-0.5"><CheckCircle2 class="h-3 w-3" /></span>
      <span v-else class="ml-auto text-2xs text-warning animate-pulse shrink-0">{{ t('streamLog.waiting') }}</span>
    </button>
    <div v-if="open" class="border-t border-border px-3 py-2 space-y-3">
      <div v-for="(q, qi) in askQuestions(entry.input)" :key="qi" class="space-y-1.5">
        <div class="min-w-0 text-xs font-medium text-foreground/85 [overflow-wrap:anywhere]">{{ q.question }}</div>
        <div v-for="(opt, oi) in q.options" :key="oi" class="flex gap-2 text-2xs pl-2">
          <Circle class="h-3 w-3 mt-0.5 shrink-0 text-foreground/30" />
          <div class="min-w-0 [overflow-wrap:anywhere]"><span class="font-medium text-foreground/80">{{ opt.label }}</span><span v-if="opt.description" class="text-muted-foreground"> — {{ opt.description }}</span></div>
        </div>
      </div>
      <div v-if="entry.result" class="pt-1 border-t border-border">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1 mt-2">{{ t('streamLog.answer') }}</div>
        <pre class="text-2xs font-mono text-success whitespace-pre-wrap break-words">{{ entry.result.content }}</pre>
      </div>
    </div>
  </div>

  <!-- TodoWrite: render the plan as a status checklist. -->
  <div
    v-else-if="entry.kind === 'tool' && isTodoTool(entry.name)"
    class="tool-card"
    :class="['border-border', toolStyle(entry.name).barClass]"
  >
    <button class="w-full flex items-center gap-2 px-3 py-1.5 text-left hover:bg-foreground/[0.07] transition-colors cursor-pointer" :aria-expanded="!!open" @click="emit('toggle')">
      <ChevronRight class="h-3 w-3 text-foreground/40 transition-transform shrink-0" :class="{ 'rotate-90': open }" />
      <ListTodo class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ t('streamLog.todos') }}</span>
      <span class="text-2xs text-muted-foreground tabular-nums shrink-0">{{ todoStats(entry.input).done }}/{{ todoStats(entry.input).total }}</span>
      <span class="text-2xs text-muted-foreground truncate">{{ todoItems(entry.input).find((t) => t.status === 'in_progress')?.content }}</span>
    </button>
    <div v-if="open" class="border-t border-border px-3 py-2 space-y-1">
      <div v-for="(t, ti) in todoItems(entry.input)" :key="ti" class="flex items-start gap-2 text-xs">
        <CheckCircle2 v-if="t.status === 'completed'" class="h-3.5 w-3.5 mt-0.5 shrink-0 text-success" />
        <CircleDot v-else-if="t.status === 'in_progress'" class="h-3.5 w-3.5 mt-0.5 shrink-0 text-warning animate-pulse" />
        <Circle v-else class="h-3.5 w-3.5 mt-0.5 shrink-0 text-foreground/30" />
        <span class="min-w-0 [overflow-wrap:anywhere]" :class="{
          'line-through text-muted-foreground': t.status === 'completed',
          'text-foreground/85 font-medium': t.status === 'in_progress',
          'text-foreground/70': t.status === 'pending',
        }">{{ t.content }}</span>
      </div>
    </div>
  </div>

  <TaskToolCard v-else-if="entry.kind === 'tool' && isTaskCardTool(entry.name)" :entry="entry" :entries="entries" />
  <!-- ToolSearch: the search query + matched tools. -->
  <div
    v-else-if="entry.kind === 'tool' && isToolSearchTool(entry.name)"
    class="tool-card"
    :class="entry.result?.is_error ? 'border-border border-l-destructive/70' : ['border-border', toolStyle(entry.name).barClass]"
  >
    <button class="w-full flex items-center gap-2 px-3 py-1.5 text-left hover:bg-foreground/[0.07] transition-colors cursor-pointer" :aria-expanded="!!open" @click="emit('toggle')">
      <ChevronRight class="h-3 w-3 text-foreground/40 transition-transform shrink-0" :class="{ 'rotate-90': open }" />
      <Search class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ t('streamLog.toolSearch') }}</span>
      <span class="text-2xs font-mono text-muted-foreground truncate">{{ toolSearchQuery(entry.input) }}</span>
      <span v-if="entry.result?.is_error" class="ml-auto text-2xs text-destructive shrink-0 flex items-center gap-0.5"><XCircle class="h-3 w-3" />{{ t('streamLog.error') }}</span>
      <span v-else-if="entry.result" class="ml-auto text-2xs text-success shrink-0 flex items-center gap-0.5"><CheckCircle2 class="h-3 w-3" /></span>
      <span v-else class="ml-auto text-2xs text-warning animate-pulse shrink-0">{{ runningText(entry, t('streamLog.searching'), !!running, now) }}</span>
    </button>
    <div v-if="open" class="border-t border-border">
      <div v-if="entry.result" class="px-3 py-2">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">{{ entry.result.is_error ? t('streamLog.error') : t('streamLog.matches') }}</div>
        <pre class="text-2xs font-mono whitespace-pre-wrap break-words max-h-96 overflow-auto" :class="entry.result.is_error ? 'text-destructive' : 'text-foreground/70'">{{ entry.result.content }}</pre>
      </div>
    </div>
  </div>

  <!-- WebFetch / WebSearch: fetched content rendered as markdown. -->
  <div
    v-else-if="entry.kind === 'tool' && isWebTool(entry.name)"
    class="tool-card"
    :class="entry.result?.is_error ? 'border-border border-l-destructive/70' : ['border-border', toolStyle(entry.name).barClass]"
  >
    <button class="w-full flex items-center gap-2 px-3 py-1.5 text-left hover:bg-foreground/[0.07] transition-colors cursor-pointer" :aria-expanded="!!open" @click="emit('toggle')">
      <ChevronRight class="h-3 w-3 text-foreground/40 transition-transform shrink-0" :class="{ 'rotate-90': open }" />
      <Globe class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ entry.name.toLowerCase() === 'websearch' ? t('streamLog.webSearch') : t('streamLog.webFetch') }}</span>
      <span class="text-2xs font-mono text-muted-foreground truncate">{{ previewInput(entry.input) }}</span>
      <span v-if="entry.result?.is_error" class="ml-auto text-2xs text-destructive shrink-0 flex items-center gap-0.5"><XCircle class="h-3 w-3" />{{ t('streamLog.error') }}</span>
      <span v-else-if="entry.result" class="ml-auto text-2xs text-success shrink-0 flex items-center gap-0.5"><CheckCircle2 class="h-3 w-3" /></span>
      <span v-else class="ml-auto text-2xs text-warning animate-pulse shrink-0">{{ runningText(entry, t('streamLog.loading'), !!running, now) }}</span>
    </button>
    <div v-if="open && entry.result" class="border-t border-border px-3 py-2">
      <div
        v-if="!entry.result.is_error"
        v-file-links v-mermaid v-copy-code
        v-html="renderText(entry.result.content)"
        class="markdown-output text-sm leading-relaxed text-foreground max-h-[32rem] overflow-auto"
        @click="onProseClick"
      />
      <pre v-else class="text-2xs font-mono text-destructive whitespace-pre-wrap break-words max-h-96 overflow-auto">{{ entry.result.content }}</pre>
    </div>
  </div>

  <!-- ExitPlanMode: Claude's proposed plan, rendered as markdown. -->
  <div
    v-else-if="entry.kind === 'tool' && isPlanTool(entry.name)"
    class="tool-card"
    :class="['border-border', toolStyle(entry.name).barClass]"
  >
    <button class="w-full flex items-center gap-2 px-3 py-1.5 text-left hover:bg-foreground/[0.07] transition-colors cursor-pointer" :aria-expanded="!!open" @click="emit('toggle')">
      <ChevronRight class="h-3 w-3 text-foreground/40 transition-transform shrink-0" :class="{ 'rotate-90': open }" />
      <ClipboardList class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ t('streamLog.plan') }}</span>
      <span class="text-2xs text-muted-foreground truncate">{{ t('streamLog.proposedPlan') }}</span>
    </button>
    <div v-if="open" class="border-t border-border px-3 py-2">
      <div
        v-file-links v-mermaid v-copy-code
        v-html="renderText(planContent(entry.input))"
        class="markdown-output text-sm leading-relaxed text-foreground"
        @click="onProseClick"
      />
    </div>
  </div>

  <!-- MCP tool / elicitation: server + action are surfaced up front. -->
  <div
    v-else-if="entry.kind === 'tool' && isMcpTool(entry.name)"
    class="tool-card"
    :class="entry.result?.is_error ? 'border-border border-l-destructive/70' : ['border-border', toolStyle(entry.name).barClass]"
  >
    <button class="w-full flex items-center gap-2 px-3 py-1.5 text-left hover:bg-foreground/[0.07] transition-colors cursor-pointer" :aria-expanded="!!open" @click="emit('toggle')">
      <ChevronRight class="h-3 w-3 text-foreground/40 transition-transform shrink-0" :class="{ 'rotate-90': open }" />
      <Server class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="text-xs font-mono font-semibold shrink-0 text-foreground/80">{{ t('streamLog.mcp') }}</span>
      <span class="text-2xs font-mono shrink-0 rounded border border-border bg-foreground/4 px-1.5 py-0.5 text-muted-foreground truncate max-w-[10rem]" :title="mcpServerLabel(entry)">
        {{ mcpServerLabel(entry) }}
      </span>
      <span class="text-xs text-foreground/80 truncate">{{ mcpActionLabel(entry) }}</span>
      <span v-if="mcpSummary(entry)" class="text-2xs text-muted-foreground truncate">{{ mcpSummary(entry) }}</span>
      <span v-if="entry.result?.is_error" class="ml-auto text-2xs text-destructive shrink-0 flex items-center gap-0.5"><XCircle class="h-3 w-3" />{{ t('streamLog.denied') }}</span>
      <span v-else-if="entry.result" class="ml-auto text-2xs text-success shrink-0 flex items-center gap-0.5"><CheckCircle2 class="h-3 w-3" /></span>
      <span v-else class="ml-auto text-2xs text-warning animate-pulse shrink-0">{{ runningText(entry, t('streamLog.waiting'), !!running, now) }}</span>
    </button>
    <div v-if="open" class="border-t border-border">
      <div class="grid grid-cols-[6rem_minmax(0,1fr)] gap-x-3 gap-y-1 px-3 py-2 bg-black/20 dark:bg-black/25 text-2xs">
        <div class="uppercase tracking-wider text-muted-foreground">{{ t('streamLog.field.server') }}</div>
        <div class="font-mono text-foreground/75 truncate">{{ mcpServerLabel(entry) }}</div>
        <div class="uppercase tracking-wider text-muted-foreground">{{ t('streamLog.field.action') }}</div>
        <div class="font-mono text-foreground/75 truncate">{{ mcpActionLabel(entry) }}</div>
        <template v-if="mcpSummary(entry)">
          <div class="uppercase tracking-wider text-muted-foreground">{{ t('streamLog.field.message') }}</div>
          <div class="text-foreground/70 whitespace-pre-wrap break-words">{{ mcpSummary(entry) }}</div>
        </template>
      </div>
      <div class="px-3 py-2 border-t border-border">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">{{ t('streamLog.field.input') }}</div>
        <pre class="text-2xs font-mono text-foreground/70 whitespace-pre-wrap break-words max-h-60 overflow-auto">{{ prettyInput(entry.input) }}</pre>
      </div>
      <div v-if="entry.result" class="px-3 py-2 border-t border-border">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">{{ entry.result.is_error ? t('streamLog.status') : t('streamLog.output') }}</div>
        <ToolResultImages v-if="entry.result.images" class="mb-1" :images="entry.result.images" :run-id="runId" />
        <pre
          v-if="entry.result.content || !entry.result.images"
          class="text-2xs font-mono whitespace-pre-wrap break-words max-h-96 overflow-auto"
          :class="entry.result.is_error ? 'text-destructive' : 'text-foreground/70'"
        >{{ entry.result.content }}</pre>
      </div>
    </div>
  </div>

  <!-- Tool call -->
  <div
    v-else-if="entry.kind === 'tool'"
    class="tool-card"
    :class="entry.result?.is_error
      ? 'border-border border-l-destructive/70'
      : ['border-border', toolStyle(entry.name).barClass]"
  >
    <div class="relative flex items-center gap-2 px-3 py-1.5 hover:bg-foreground/[0.07] transition-colors">
      <button class="flex items-center gap-2 cursor-pointer after:absolute after:inset-0" :aria-expanded="!!open" @click="emit('toggle')">
        <ChevronRight
          class="h-3 w-3 text-foreground/40 transition-transform shrink-0"
          :class="{ 'rotate-90': open }"
        />
        <component
          :is="toolStyle(entry.name).icon"
          class="h-3.5 w-3.5 shrink-0"
          :class="toolStyle(entry.name).iconClass"
        />
        <span class="text-xs font-mono font-semibold shrink-0" :class="toolStyle(entry.name).nameClass">{{ entry.name }}</span>
      </button>
      <!-- File-based tool: the path is clickable to preview the file. -->
      <button type="button"
        v-if="fileTarget(entry.input)"
        class="relative z-[1] text-2xs font-mono text-info truncate underline decoration-dotted underline-offset-2 cursor-pointer"
        :title="t('misc.ide.openFile', { path: fileTarget(entry.input) })"
        @click="emit('open-file', fileTarget(entry.input)!)"
      >{{ fileTarget(entry.input) }}</button>
      <span v-else class="text-2xs font-mono text-muted-foreground truncate">{{ previewInput(entry.input) }}</span>
      <span v-if="entry.result?.is_error" class="ml-auto text-2xs text-destructive shrink-0 flex items-center gap-0.5">
        <XCircle class="h-3 w-3" />{{ t('streamLog.error') }}
      </span>
      <span v-else-if="entry.result" class="ml-auto text-2xs text-success shrink-0 flex items-center gap-0.5">
        <CheckCircle2 class="h-3 w-3" />
      </span>
      <span v-else class="ml-auto text-2xs text-warning animate-pulse shrink-0">{{ runningText(entry, t('streamLog.running'), !!running, now) }}</span>
    </div>
    <div v-if="open" class="border-t border-border">
      <div class="px-3 py-2 bg-black/20 dark:bg-black/25">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">{{ t('streamLog.field.input') }}</div>
        <pre class="text-2xs font-mono text-foreground/70 whitespace-pre-wrap break-words">{{ prettyInput(entry.input) }}</pre>
      </div>
      <div v-if="entry.result" class="px-3 py-2 border-t border-border">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">
          {{ entry.result.is_error ? t('streamLog.error') : t('streamLog.output') }}
        </div>
        <ToolResultImages v-if="entry.result.images" class="mb-1" :images="entry.result.images" :run-id="runId" />
        <pre
          v-if="entry.result.content || !entry.result.images"
          class="text-2xs font-mono whitespace-pre-wrap break-words max-h-96 overflow-auto"
          :class="entry.result.is_error ? 'text-destructive' : 'text-foreground/70'"
        >{{ entry.result.content }}</pre>
      </div>
    </div>
  </div>
</template>
