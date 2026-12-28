<script setup lang="ts">
// Worktree setup / cleanup runs of Conductor workers on the Processes screen: phase, worker,
// state, what failed, and the log tail. Shown only once a run exists in this app session.
import { reactive } from 'vue'
import { useI18n } from 'vue-i18n'
import { backendErrorText } from '@/lib/backendError'
import { FileText, FolderGit2 } from 'lucide-vue-next'
import { Badge, Button, Card, InfoTip } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { CMD_WORKTREE_SCRIPT_LOG, type RunState, type ScriptLog, type ScriptRunView } from '@/lib/worktreeScripts'
import { useWorktreeScriptsStore } from '@/stores/worktreeScripts'

const { t } = useI18n()
const store = useWorktreeScriptsStore()
void store.init()

/** Open log panels: run id → its last read (or the error). */
const logs = reactive(new Map<string, ScriptLog | { error: string }>())

const TONE: Record<RunState, 'running' | 'success' | 'error'> = {
  running: 'running',
  done: 'success',
  failed: 'error',
  timed_out: 'error',
}

async function toggleLog(r: ScriptRunView) {
  if (logs.has(r.id)) {
    logs.delete(r.id)
    return
  }
  try {
    logs.set(r.id, await invoke<ScriptLog>(CMD_WORKTREE_SCRIPT_LOG, { id: r.id }))
  } catch (e) {
    logs.set(r.id, { error: backendErrorText(e, t) })
  }
}

function logOf(id: string): ScriptLog | null {
  const l = logs.get(id)
  return l && !('error' in l) ? l : null
}

function logError(id: string): string | null {
  const l = logs.get(id)
  return l && 'error' in l ? l.error : null
}

function time(iso: string): string {
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleTimeString()
}
</script>

<template>
  <Card v-if="store.runs.length > 0" body-class="divide-y divide-border/50">
    <template #header>
      <FolderGit2 class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('processes.worktreeScripts.title') }}</span>
      <span class="flex min-w-0 flex-1 items-center"><InfoTip :text="t('processes.worktreeScripts.hint')" /></span>
    </template>

    <div v-for="r in store.runs" :key="r.id" class="px-3 py-2">
      <div class="flex items-center gap-2">
        <Badge :tone="TONE[r.state]" size="xs" class="shrink-0">{{ t(`processes.worktreeScripts.state.${r.state}`) }}</Badge>
        <div class="min-w-0 flex-1">
          <span class="block truncate text-sm leading-tight">
            {{ t(`processes.worktreeScripts.phase.${r.phase}`) }}
            <span class="font-mono text-2xs text-muted-foreground">{{ t('processes.worktreeScripts.worker', { id: r.worker_id.slice(0, 8) }) }}</span>
          </span>
          <span v-if="r.summary" class="block truncate text-2xs text-destructive leading-tight" :title="r.summary">{{ r.summary }}</span>
        </div>
        <span class="shrink-0 text-2xs text-muted-foreground tabular-nums">{{ time(r.started_at) }}</span>
        <Button
          variant="ghost"
          size="icon-sm"
          :title="t('processes.worktreeScripts.log')"
          :aria-label="t('processes.worktreeScripts.log')"
          :aria-expanded="logs.has(r.id)"
          @click="toggleLog(r)"
        >
          <FileText class="h-3.5 w-3.5" />
        </Button>
      </div>
      <p v-if="logError(r.id)" class="mt-1 pl-1 text-2xs text-muted-foreground">{{ logError(r.id) }}</p>
      <template v-else-if="logOf(r.id)">
        <p v-if="logOf(r.id)?.truncated" class="mt-1 pl-1 text-2xs text-muted-foreground">
          {{ t('processes.worktreeScripts.logTruncated') }}
        </p>
        <pre class="mt-1 max-h-64 overflow-auto rounded bg-muted/50 p-2 font-mono text-2xs whitespace-pre-wrap">{{
          logOf(r.id)?.text || t('processes.worktreeScripts.logEmpty')
        }}</pre>
      </template>
    </div>
  </Card>
</template>
