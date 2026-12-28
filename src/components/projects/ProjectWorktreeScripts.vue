<script setup lang="ts">
// Project › Worktree scripts: the Setup and Cleanup commands Conductor workers' worktrees get.
// Stored in the app DB, never read from the repository. Each list is edited as a draft and
// saved whole; the backend validates the save (the row only warns early) and runs nothing.
import { onMounted, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { FolderGit2, Plus } from 'lucide-vue-next'
import { Banner, Button, Card, InfoTip } from '@/components/ui'
import FeatureOffHint from '@/components/FeatureOffHint.vue'
import WorktreeScriptRow from '@/components/projects/WorktreeScriptRow.vue'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { invoke } from '@/lib/tauri'
import {
  CMD_WORKTREE_SCRIPTS_GET,
  CMD_WORKTREE_SCRIPTS_SAVE,
  MAX_PER_PHASE,
  PHASES,
  WORKTREE_FEATURE,
  fromScripts,
  isDirty,
  moveScript,
  newScript,
  toInputs,
  type Script,
  type ScriptDraft,
  type ScriptPhase,
  type WorktreeScriptsView,
} from '@/lib/worktreeScripts'
import { useFeaturesStore } from '@/stores/features'
import type { Project } from '@/stores/projects'

const props = defineProps<{ project: Project }>()

const { t } = useI18n()
const { toast } = useToast()
const features = useFeaturesStore()

const view = ref<WorktreeScriptsView | null>(null)
const loadError = ref<string | null>(null)
const drafts = reactive<Record<ScriptPhase, ScriptDraft[]>>({ setup: [], cleanup: [] })
const saving = reactive<Record<ScriptPhase, boolean>>({ setup: false, cleanup: false })
const saveError = reactive<Record<ScriptPhase, string | null>>({ setup: null, cleanup: null })

async function load() {
  const id = props.project.id
  loadError.value = null
  view.value = null
  try {
    const next = await invoke<WorktreeScriptsView>(CMD_WORKTREE_SCRIPTS_GET, { projectId: id })
    if (id !== props.project.id) return
    view.value = next
    for (const phase of PHASES) {
      drafts[phase] = fromScripts(next[phase])
      saveError[phase] = null
    }
  } catch (e) {
    if (id === props.project.id) loadError.value = backendErrorText(e, t)
  }
}
onMounted(load)
watch(() => props.project.id, load)

function dirty(phase: ScriptPhase): boolean {
  return !!view.value && isDirty(drafts[phase], view.value[phase])
}

function add(phase: ScriptPhase) {
  drafts[phase] = [...drafts[phase], newScript(phase)]
}

function update(phase: ScriptPhase, i: number, d: ScriptDraft) {
  drafts[phase] = drafts[phase].map((x, j) => (j === i ? d : x))
}

function move(phase: ScriptPhase, from: number, to: number) {
  drafts[phase] = moveScript(drafts[phase], from, to)
}

function remove(phase: ScriptPhase, i: number) {
  drafts[phase] = drafts[phase].filter((_, j) => j !== i)
}

function discard(phase: ScriptPhase) {
  if (!view.value) return
  drafts[phase] = fromScripts(view.value[phase])
  saveError[phase] = null
}

async function save(phase: ScriptPhase) {
  if (!view.value) return
  const id = props.project.id
  saving[phase] = true
  saveError[phase] = null
  try {
    const saved = await invoke<Script[]>(CMD_WORKTREE_SCRIPTS_SAVE, { projectId: id, phase, scripts: toInputs(drafts[phase]) })
    if (id !== props.project.id || !view.value) return
    view.value = { ...view.value, [phase]: saved }
    drafts[phase] = fromScripts(saved)
    toast.success(t('projectDetail.worktreeScripts.saved'))
  } catch (e) {
    saveError[phase] = backendErrorText(e, t)
  } finally {
    saving[phase] = false
  }
}
</script>

<template>
  <div class="max-w-2xl space-y-4">
    <p class="text-xs text-muted-foreground">{{ t('projectDetail.worktreeScripts.intro') }}</p>

    <Banner v-if="features.loaded && !features.isOn(WORKTREE_FEATURE)" tone="info">
      {{ t('projectDetail.worktreeScripts.featureOff') }}
      <template #actions>
        <FeatureOffHint :features="[WORKTREE_FEATURE]" />
      </template>
    </Banner>

    <div v-if="!view && !loadError" class="h-28 animate-pulse rounded-lg border border-border bg-card" />

    <Banner v-else-if="loadError" tone="destructive" live>
      <p class="font-medium">{{ t('projectDetail.worktreeScripts.loadError') }}</p>
      <p class="break-words text-2xs opacity-80">{{ loadError }}</p>
      <template #actions>
        <Button variant="outline" size="sm" @click="load">{{ t('projectDetail.worktreeScripts.retry') }}</Button>
      </template>
    </Banner>

    <template v-else-if="view">
      <Card v-for="phase in PHASES" :key="phase" body-class="divide-y divide-border/50">
        <template #header>
          <FolderGit2 class="h-3.5 w-3.5 text-muted-foreground" />
          <span class="text-xs font-semibold">{{ t(`projectDetail.worktreeScripts.${phase}`) }}</span>
          <InfoTip :text="t(`projectDetail.worktreeScripts.${phase}Hint`)" />
          <InfoTip v-if="phase === 'setup'" :text="t('projectDetail.worktreeScripts.slowSpawnHint')" />
          <span class="ml-auto flex shrink-0 items-center">
            <Button variant="outline" size="sm" :disabled="drafts[phase].length >= MAX_PER_PHASE" @click="add(phase)">
              <Plus class="h-3.5 w-3.5" />
              {{ t('projectDetail.worktreeScripts.add') }}
            </Button>
          </span>
        </template>

        <p v-if="!drafts[phase].length" class="px-4 py-6 text-center text-sm text-muted-foreground">
          {{ t('projectDetail.worktreeScripts.empty') }}
        </p>
        <WorktreeScriptRow
          v-for="(d, i) in drafts[phase]"
          :key="d.key"
          :model-value="d"
          :shell="view.shell"
          :index="i"
          :count="drafts[phase].length"
          :max-timeout="view.max_timeout_s"
          @update:model-value="update(phase, i, $event)"
          @move="move(phase, i, $event)"
          @remove="remove(phase, i)"
        />

        <div v-if="dirty(phase) || saveError[phase]" class="space-y-2 px-4 py-3">
          <p v-if="saveError[phase]" class="break-words text-2xs text-destructive" role="alert">{{ saveError[phase] }}</p>
          <div class="flex justify-end gap-2">
            <Button variant="ghost" size="sm" :disabled="saving[phase]" @click="discard(phase)">
              {{ t('projectDetail.worktreeScripts.discard') }}
            </Button>
            <Button size="sm" :disabled="saving[phase] || !dirty(phase)" @click="save(phase)">
              {{ t('projectDetail.worktreeScripts.save') }}
            </Button>
          </div>
        </div>
      </Card>
    </template>
  </div>
</template>
