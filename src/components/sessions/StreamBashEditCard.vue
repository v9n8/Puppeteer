<script setup lang="ts">
// The Bash and Edit tool cards of the run log (components/StreamLog.vue): a
// terminal with the command and its output, or the call's diff. They read only
// their props and emit, so the log's v-memo still decides when a card renders;
// a running call's own 1 s clock (useRunningClock) re-renders only that card.
import { useI18n } from 'vue-i18n'
import { ChevronRight, CheckCircle2, XCircle, Terminal, Copy, Check } from 'lucide-vue-next'
import type { StreamEntry } from '@/lib/streamEvents'
import { editParts, editStats } from '@/lib/editStats'
import { DIFF_ADD_STAT, DIFF_DEL_STAT } from '@/lib/diffTone'
import { toolFileTargets } from '@/lib/toolFiles'
import { asObj, asStr, bashInfo, extraFileCount, fileTarget, isBash } from '@/lib/streamLogTools'
import { toolTicks } from '@/lib/runningDuration'
import type { StreamLogDesktop } from '../streamLogDesktop'
import DiffView from '../DiffView.vue'
import { toolStyle, useRunningText } from './streamToolLook'
import { useRunningClock } from './useRunningClock'

const props = defineProps<{
  entry: Extract<StreamEntry, { kind: 'tool' }>
  /** The run is live: a running call counts its time up from its start mark. */
  running?: boolean
  open?: boolean
  /** The command was just copied: the button says so for a moment. */
  copied?: boolean
  runId?: string | null
  /** The log's desktop parts (live Bash output), null in the phone controller. */
  desktop: StreamLogDesktop | null
}>()

const emit = defineEmits<{
  (e: 'toggle'): void
  (e: 'copy'): void
  (e: 'open-file', path: string, line?: number | null): void
}>()

const { t } = useI18n()
const runningText = useRunningText()
const now = useRunningClock(() => toolTicks(props.entry, !!props.running))

// The header's primary line: purpose (description) when available, else the
// command itself. Shell-management tools (BashOutput / KillShell / KillBash)
// carry no command — they reference a background shell by id — so fall back to
// a readable label instead of showing a blank line.
function bashHeadline(name: string, input: unknown): string {
  const { description, command } = bashInfo(input)
  if (description) return description
  if (command) return command
  const o = asObj(input)
  const shellRef = asStr(o.bash_id) || asStr(o.shell_id)
  const n = (name || '').toLowerCase()
  if (n === 'bashoutput') return shellRef ? t('streamLog.readOutputWithRef', { ref: shellRef }) : t('streamLog.readShellOutput')
  if (n === 'killshell' || n === 'killbash') return shellRef ? t('streamLog.killShellWithRef', { ref: shellRef }) : t('streamLog.killShell')
  return name || t('streamLog.fallbackCommand')
}
</script>

<template>
  <!-- Bash-family tool call — terminal-style card: purpose headline, the real
       command in a copyable terminal block, then its output. -->
  <div
    v-if="entry.kind === 'tool' && isBash(entry.name)"
    class="tool-card"
    :class="entry.result?.is_error
      ? 'border-border border-l-destructive/70'
      : ['border-border', toolStyle(entry.name).barClass]"
  >
    <button
      class="w-full flex items-center gap-2 px-3 py-1.5 text-left hover:bg-foreground/[0.07] transition-colors cursor-pointer"
      :aria-expanded="!!open"
      @click="emit('toggle')"
    >
      <ChevronRight
        class="h-3 w-3 text-foreground/40 transition-transform shrink-0"
        :class="{ 'rotate-90': open }"
      />
      <Terminal class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <!-- Primary line: the command's purpose (description), or the command
           itself when no description was provided. -->
      <span class="text-xs text-foreground/80 truncate">{{ bashHeadline(entry.name, entry.input) }}</span>
      <span
        v-if="bashInfo(entry.input).background"
        class="text-2xs uppercase tracking-wider text-muted-foreground border border-border rounded px-1 shrink-0"
      >{{ t('streamLog.bgBadge') }}</span>
      <span v-if="entry.result?.is_error" class="ml-auto text-2xs text-destructive shrink-0 flex items-center gap-0.5">
        <XCircle class="h-3 w-3" />{{ t('streamLog.error') }}
      </span>
      <span v-else-if="entry.result" class="ml-auto text-2xs text-success shrink-0 flex items-center gap-0.5">
        <CheckCircle2 class="h-3 w-3" />
      </span>
      <span v-else class="ml-auto text-2xs text-warning animate-pulse shrink-0">{{ runningText(entry, t('streamLog.running'), !!running, now) }}</span>
    </button>
    <div v-if="open" class="border-t border-border">
      <!-- Real command executed on the machine — terminal look + copy.
           Shell-management tools (BashOutput/KillShell) carry no command,
           so skip the block entirely rather than render an empty `$`. -->
      <div v-if="bashInfo(entry.input).command" class="px-3 py-2 bg-zinc-950/90 dark:bg-black/40 relative group/cmd">
        <div class="text-2xs uppercase tracking-wider text-white/60 mb-1 flex items-center justify-between">
          <span>{{ t('streamLog.command') }}</span>
          <button
            class="inline-flex items-center gap-1 text-white/60 hover:text-white cursor-pointer"
            :title="copied ? t('streamLog.copied') : t('streamLog.copyCommand')"
            @click.stop="emit('copy')"
          >
            <component :is="copied ? Check : Copy" class="h-3 w-3" />
            <span class="text-2xs">{{ copied ? t('streamLog.copiedShort') : t('streamLog.copyShort') }}</span>
          </button>
        </div>
        <pre class="text-2xs font-mono text-emerald-300/90 whitespace-pre-wrap break-words leading-relaxed"><span class="select-none text-emerald-500/60">$ </span>{{ bashInfo(entry.input).command }}</pre>
      </div>
      <component :is="desktop.BashLiveOutput" v-if="runId && desktop" :run-id="runId" :tool-use-id="entry.id" />
      <!-- Command output (stdout/stderr). -->
      <div v-if="entry.result" class="px-3 py-2 border-t border-border">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">
          {{ entry.result.is_error ? t('streamLog.error') : t('streamLog.output') }}
        </div>
        <pre
          v-if="entry.result.content"
          class="text-2xs font-mono whitespace-pre-wrap break-words max-h-96 overflow-auto"
          :class="entry.result.is_error ? 'text-destructive' : 'text-foreground/70'"
        >{{ entry.result.content }}</pre>
        <div v-else class="text-2xs font-mono text-muted-foreground italic">{{ t('streamLog.noOutput') }}</div>
      </div>
    </div>
  </div>

  <!-- File-editing tool call (Edit / MultiEdit / Write) — unified diff view. -->
  <div
    v-else
    class="rounded-md border border-l-[3px] bg-card overflow-hidden"
    :class="entry.result?.is_error
      ? 'border-border border-l-destructive/70'
      : ['border-border', toolStyle(entry.name).barClass]"
  >
    <div class="relative flex items-center gap-2 h-8 px-2.5 bg-muted hover:bg-accent transition-colors">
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
      <button type="button"
        v-if="fileTarget(entry.input)"
        class="relative z-[1] text-2xs font-mono text-info truncate underline decoration-dotted underline-offset-2 cursor-pointer"
        :title="t('streamLog.openFile', { path: fileTarget(entry.input) })"
        @click="emit('open-file', fileTarget(entry.input)!)"
      >{{ fileTarget(entry.input) }}</button>
      <!-- One Codex patch can span several files; the rest are listed below. -->
      <span
        v-if="extraFileCount(entry.input)"
        class="relative z-[1] text-2xs font-mono text-muted-foreground shrink-0"
        :title="toolFileTargets(entry.input).join('\n')"
      >{{ t('streamLog.moreFiles', { count: extraFileCount(entry.input) }) }}</span>
      <!-- +added / −removed stat badge -->
      <span
        v-if="editStats(entry.name, entry.input).added || editStats(entry.name, entry.input).removed"
        class="text-2xs font-mono shrink-0 flex items-center gap-1"
      >
        <span v-if="editStats(entry.name, entry.input).added" :class="DIFF_ADD_STAT">+{{ editStats(entry.name, entry.input).added }}</span>
        <span v-if="editStats(entry.name, entry.input).removed" :class="DIFF_DEL_STAT">−{{ editStats(entry.name, entry.input).removed }}</span>
      </span>
      <span v-if="entry.result?.is_error" class="ml-auto text-2xs text-destructive shrink-0 flex items-center gap-0.5">
        <XCircle class="h-3 w-3" />{{ t('streamLog.error') }}
      </span>
      <span v-else-if="entry.result" class="ml-auto text-2xs text-success shrink-0 flex items-center gap-0.5">
        <CheckCircle2 class="h-3 w-3" />
      </span>
      <span v-else class="ml-auto text-2xs text-warning animate-pulse shrink-0">{{ runningText(entry, t('streamLog.running'), !!running, now) }}</span>
    </div>
    <div v-if="open" class="border-t border-border p-2 space-y-2">
      <template v-for="(part, pi) in editParts(entry.name, entry.input)" :key="pi">
        <!-- Per-file heading, shown once per file when a call spans several.
             A single-file call already names it in the header. -->
        <button type="button"
          v-if="part.path && extraFileCount(entry.input) && part.path !== editParts(entry.name, entry.input)[pi - 1]?.path"
          class="w-full text-left px-1 pt-1 text-2xs font-mono text-info truncate underline decoration-dotted underline-offset-2 cursor-pointer"
          :title="t('streamLog.openFile', { path: part.path })"
          @click="emit('open-file', part.path!)"
        >{{ part.path }}</button>
        <DiffView :before="part.before" :after="part.after" />
      </template>
      <div v-if="entry.result?.is_error" class="px-1">
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">{{ t('streamLog.error') }}</div>
        <pre class="text-2xs font-mono text-destructive whitespace-pre-wrap break-words max-h-60 overflow-auto">{{ entry.result.content }}</pre>
      </div>
    </div>
  </div>
</template>
