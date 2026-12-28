<script setup lang="ts">
// The agents panel (or its thin rail): the session's workers (Conductor) and
// the open run's sub-agents (UX-111), each section only when it has any.
// RunView shows the panel once either does. State lives in useRunSession.
// `detached`: the panel fills the run's agents window (UX-119), always open.
// `away`: that window is open, so here the panel only offers to bring it forward (UX-120).
import { computed, onBeforeUnmount } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit } from '@tauri-apps/api/event'
import { AppWindow, Cpu, Pencil, Loader2, Network, ChevronLeft, ChevronRight, SquareArrowDownLeft, SquareArrowOutUpRight } from 'lucide-vue-next'
import ConductorWorkerPanel from '@/components/conductor/ConductorWorkerPanel.vue'
import { Button, Input } from '@/components/ui'
import { enterUnlessIme, isImeKey } from '@/lib/imeKey'
import { WINDOW_OPEN_RUN, type WindowOpenRun } from '@/lib/sessionLinks'
import { dockAgentsToMain } from '@/lib/sessionWindow'
import { registerMergeBack } from '@/lib/windowsOverlay'
import SubagentPanel from './SubagentPanel.vue'
import { useRunSession } from './useRunSession'

const props = defineProps<{ detached?: boolean; away?: boolean }>()

const { t } = useI18n()
const {
  conductorStore, currentRunId, conductorWorkers, conductorEvents, workerPanelOpen,
  setWorkerPanelOpen, editingWorkerCap, workerCapDraft, savingWorkerCap, beginEditWorkerCap,
  editWorkerCapFromRail, cancelEditWorkerCap, commitWorkerCap, effectiveWorkerCap,
  openSession, showWorkerPanel, subagents, projectId, detachAgents,
} = useRunSession()

const open = computed(() => props.detached || workerPanelOpen.value)
// The agents window has no transcript to show a worker in: the main window opens it.
function openRun(runId: string) {
  if (!props.detached) return void openSession(runId)
  if (!runId) return
  emit<WindowOpenRun>(WINDOW_OPEN_RUN, { projectId: projectId.value, runId }).catch((e) => {
    console.error('[RunWorkerSidebar] cannot open the worker in the main window', runId, e)
  })
}

// "Back to main window", as in a session's own window (RunHeader, UX-121).
async function dock() {
  if (!currentRunId.value) return
  try {
    await dockAgentsToMain(currentRunId.value, projectId.value)
  } catch (e) {
    console.error('[RunWorkerSidebar] cannot move the agents panel back to the main window', e)
  }
}
// The "Open windows" overlay of another window asks this agents window to move back.
if (props.detached) onBeforeUnmount(registerMergeBack(dock))
</script>

<template>
  <aside
    class="flex flex-col overflow-hidden bg-card/20"
    :class="detached ? 'min-w-0 flex-1' : ['shrink-0 border-l border-border/60 transition-[width]', workerPanelOpen ? 'w-80' : 'w-9']"
  >
    <div class="flex items-center gap-1.5 px-2 h-8 border-b border-border/60 shrink-0">
      <Button
        v-if="!detached"
        variant="ghost"
        size="icon-xs"
        :title="workerPanelOpen ? t('conductor.collapse') : t('conductor.expand')"
        :aria-label="workerPanelOpen ? t('conductor.collapse') : t('conductor.expand')"
        @click="setWorkerPanelOpen(!workerPanelOpen)"
      >
        <component :is="workerPanelOpen ? ChevronRight : ChevronLeft" class="h-3.5 w-3.5" />
      </Button>
      <span v-if="open" class="text-xs font-medium text-foreground/90 truncate" :class="{ 'pl-1': detached }">{{ t('agents.title') }}</span>
      <Button
        v-if="workerPanelOpen && !detached && !away"
        variant="ghost"
        size="icon-xs"
        class="ml-auto"
        :title="t('agents.detach')"
        :aria-label="t('agents.detach')"
        @click="detachAgents"
      >
        <SquareArrowOutUpRight class="h-3.5 w-3.5" />
      </Button>
      <Button
        v-if="detached"
        variant="ghost"
        size="icon-xs"
        class="ml-auto"
        :title="t('run.dockToMain')"
        :aria-label="t('run.dockToMain')"
        @click="dock"
      >
        <SquareArrowDownLeft class="h-3.5 w-3.5" />
      </Button>
    </div>

    <!-- The list lives in the agents window: opened here, the panel brings it forward
         (`detachAgents` focuses it, or opens it again if it was closed meanwhile). -->
    <div v-if="away && open" class="flex flex-col gap-2 px-3 py-3 text-xs text-muted-foreground">
      <p>{{ t('agents.awayNote') }}</p>
      <Button variant="outline" size="sm" class="w-fit" @click="detachAgents">
        <AppWindow class="h-3.5 w-3.5" />
        {{ t('agents.showWindow') }}
      </Button>
    </div>

    <!-- Rail: the worker cap and one mark per worker and per sub-agent. -->
    <template v-else-if="away" />
    <template v-else-if="!open">
      <template v-if="showWorkerPanel">
        <!-- The worker cap stays reachable — clicking expands the panel into the editor. -->
        <button
          type="button"
          class="mx-auto mt-1.5 flex shrink-0 flex-col items-center gap-0.5 rounded-md px-1 py-1 font-mono text-2xs leading-none text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer"
          :title="t('conductor.editMaxWorkers')"
          :aria-label="t('conductor.editMaxWorkers')"
          @click="editWorkerCapFromRail"
        >
          <Cpu class="h-3 w-3" />
          <span><span class="text-foreground/90">{{ conductorWorkers.length }}</span>/{{ effectiveWorkerCap }}</span>
        </button>
        <ConductorWorkerPanel
          collapsed
          :workers="conductorWorkers"
          :events="conductorEvents"
          :active-worker-id="currentRunId"
          :conductor-run-id="conductorStore.selectedId"
          @open-session="openSession"
          @back-to-conductor="openSession(conductorStore.selectedId ?? '')"
        />
      </template>
      <SubagentPanel v-if="subagents.length" collapsed />
    </template>

    <template v-else>
      <div v-if="showWorkerPanel" class="flex min-h-0 flex-1 flex-col">
        <div class="flex h-7 shrink-0 items-center gap-1.5 border-b border-border/40 px-3 text-2xs">
          <Network class="h-3 w-3 shrink-0 text-foreground/40" />
          <span class="font-medium uppercase tracking-wide text-muted-foreground">{{ t('conductor.workers') }}</span>
          <!-- Live count / editable cap. Click the cap to raise or lower the
               running conductor's worker limit live. Rendered as a compact
               pill (running / limit) with the pencil revealed on hover. -->
          <div
            v-if="editingWorkerCap"
            class="ml-auto flex items-center gap-1 shrink-0 rounded-md border border-border bg-background pl-1.5 pr-1 h-6"
          >
            <Cpu class="h-3 w-3 text-muted-foreground shrink-0" />
            <span class="text-2xs font-mono text-muted-foreground">{{ conductorWorkers.length }}/</span>
            <Input
              v-model="workerCapDraft"
              type="number"
              min="1"
              max="100"
              autofocus
              class="h-5 w-10 px-1 text-center text-2xs"
              @keydown.enter="enterUnlessIme($event, commitWorkerCap)"
              @keydown.esc="!isImeKey($event) && cancelEditWorkerCap()"
              @blur="commitWorkerCap"
            />
          </div>
          <button
            v-else
            type="button"
            class="group/cap ml-auto flex items-center gap-1 shrink-0 rounded-md border border-transparent px-1.5 h-6 text-2xs font-mono text-muted-foreground hover:text-foreground hover:border-border hover:bg-accent/60 transition-colors cursor-pointer disabled:opacity-50"
            :title="t('conductor.editMaxWorkers')"
            :aria-label="t('conductor.editMaxWorkers')"
            :disabled="savingWorkerCap"
            @click="beginEditWorkerCap"
          >
            <Cpu class="h-3 w-3 shrink-0" />
            <span :title="t('conductor.workerCount', { n: conductorWorkers.length, max: effectiveWorkerCap })">
              <span class="text-foreground/90">{{ conductorWorkers.length }}</span>/{{ effectiveWorkerCap }}
            </span>
            <component
              :is="savingWorkerCap ? Loader2 : Pencil"
              class="h-2.5 w-2.5 shrink-0 opacity-0 transition-opacity group-hover/cap:opacity-100"
              :class="{ 'animate-spin !opacity-100': savingWorkerCap }"
            />
          </button>
        </div>
        <ConductorWorkerPanel
          :workers="conductorWorkers"
          :events="conductorEvents"
          :active-worker-id="currentRunId"
          :conductor-run-id="conductorStore.selectedId"
          @open-session="openRun"
          @back-to-conductor="openRun(conductorStore.selectedId ?? '')"
        />
      </div>
      <SubagentPanel v-if="subagents.length" :class="{ 'border-t border-border/60': showWorkerPanel }" />
      <p v-if="detached && !showWorkerPanel && !subagents.length" class="px-3 py-4 text-xs text-muted-foreground">
        {{ t('agents.windowEmpty') }}
      </p>
    </template>
  </aside>
</template>
