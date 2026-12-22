<script setup lang="ts">
// A worker card's worktree setup line (running / done / failed / timed out) with its log.
// Nothing shows for a worker whose project has no setup command.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertCircle, CheckCircle2, Clock } from 'lucide-vue-next'
import { Spinner } from '@/components/ui'
import WorktreeScriptLogModal from '@/components/processes/WorktreeScriptLogModal.vue'
import { setupBadge } from '@/lib/worktreeScripts'
import { useWorktreeScriptsStore } from '@/stores/worktreeScripts'

const props = defineProps<{ workerId: string }>()

const { t } = useI18n()
const store = useWorktreeScriptsStore()
void store.init()

const run = computed(() => store.latestFor(props.workerId, 'setup'))
const badge = computed(() => setupBadge(run.value))
const logOpen = ref(false)

const TONE_CLASS = { info: 'text-info', success: 'text-success', destructive: 'text-destructive' } as const
</script>

<template>
  <div v-if="badge" class="flex items-center gap-1.5 px-3 pb-1.5 pl-8 text-2xs" :class="TONE_CLASS[badge.tone]">
    <Spinner v-if="badge.state === 'running'" size="xs" />
    <CheckCircle2 v-else-if="badge.state === 'done'" class="h-3 w-3 shrink-0" />
    <Clock v-else-if="badge.state === 'timed_out'" class="h-3 w-3 shrink-0" />
    <AlertCircle v-else class="h-3 w-3 shrink-0" />
    <span class="min-w-0 truncate" :title="run?.summary ?? undefined">{{ t(badge.labelKey) }}</span>
    <button
      v-if="badge.canViewLog"
      class="ml-auto shrink-0 cursor-pointer text-muted-foreground hover:text-foreground hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      @click="logOpen = true"
    >
      {{ t('conductor.setup.viewLog') }}
    </button>
    <WorktreeScriptLogModal :open="logOpen" :run-id="run?.id ?? null" :title="t('conductor.setup.logTitle')" @close="logOpen = false" />
  </div>
</template>
