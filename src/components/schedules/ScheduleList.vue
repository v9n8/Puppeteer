<script setup lang="ts">
// The schedules in three groups: what needs the user, what is on, what is off (each
// with its count, empty groups hidden), narrowed to one Project when the filter is set.
// An agent's proposal shows as a card of its own, first in its group.
// Skeleton rows on the first load; the empty states point to New, or to Projects.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { CalendarClock, Plus } from 'lucide-vue-next'
import { Button, CountPill, EmptyState, SectionLabel, Skeleton } from '@/components/ui'
import { useProjectsStore } from '@/stores/projects'
import type { Schedule } from '@/lib/schedules'
import { groupSchedules, showSkeleton, type ScheduleSection } from '@/lib/scheduleView'
import ScheduleRow from './ScheduleRow.vue'
import ScheduleProposalCard from './ScheduleProposalCard.vue'
import { useProposalActions } from './useScheduleActions'

const props = defineProps<{
  schedules: Schedule[]
  projectId: string | null
  loading: boolean
  loaded: boolean
  selectedId: string | null
  toggling: ReadonlySet<string>
  running: ReadonlySet<string>
  now: number
}>()
const emit = defineEmits<{
  open: [id: string, section?: ScheduleSection]
  toggle: [s: Schedule]
  'run-now': [s: Schedule]
  'show-errors': [id: string]
  create: []
}>()

const { t } = useI18n()
const router = useRouter()
const projects = useProjectsStore()
const { approving, approve, dismiss } = useProposalActions()

// A schedule runs in a project: with none, the empty list points to Projects instead of New.
const noProjects = computed(() => projects.projects.length === 0)
const groups = computed(() =>
  groupSchedules(props.schedules, props.projectId).map((g) => ({
    key: g.key,
    proposals: g.items.filter((s) => s.proposed),
    rows: g.items.filter((s) => !s.proposed),
    count: g.items.length,
  })),
)
const projectName = (id: string) => projects.projects.find((p) => p.id === id)?.name ?? id
</script>

<template>
  <div v-if="showSkeleton(loading, loaded)" class="space-y-2" role="status" :aria-label="t('schedules.list.skeleton')">
    <div v-for="i in 3" :key="i" class="flex items-start gap-3 rounded-card border border-border bg-card px-3.5 py-3">
      <Skeleton class="h-5 w-9 rounded-full" />
      <div class="flex-1 space-y-1.5">
        <Skeleton class="h-4 w-48 rounded" />
        <Skeleton class="h-3 w-72 max-w-full rounded" />
      </div>
    </div>
  </div>

  <EmptyState v-else-if="loaded && schedules.length === 0" :icon="CalendarClock" :title="t(noProjects ? 'schedules.emptyNoProject' : 'schedules.empty')" :hint="t(noProjects ? 'schedules.needProject' : 'schedules.emptyHint')">
    <Button v-if="noProjects" variant="outline" size="sm" class="mt-2" @click="router.push('/projects')">{{ t('schedules.openProjects') }}</Button>
    <Button v-else size="sm" class="mt-2" @click="emit('create')"><Plus class="h-3.5 w-3.5" />{{ t('schedules.new') }}</Button>
  </EmptyState>

  <p v-else-if="loaded && groups.length === 0" class="py-6 text-center text-xs text-muted-foreground">{{ t('schedules.list.filterEmpty') }}</p>

  <div v-else class="space-y-4">
    <section v-for="g in groups" :key="g.key" class="space-y-1.5">
      <div class="flex items-center gap-1.5">
        <SectionLabel as="h2">{{ t(`schedules.list.groups.${g.key}`) }}</SectionLabel>
        <CountPill size="sm">{{ g.count }}</CountPill>
      </div>
      <ScheduleProposalCard
        v-for="s in g.proposals"
        :key="s.id"
        :schedule="s"
        :project-name="projectName(s.project_id)"
        :selected="s.id === selectedId"
        :approving="approving.has(s.id)"
        :now="now"
        @approve="approve(s)"
        @review="emit('open', s.id)"
        @dismiss="dismiss(s)"
      />
      <div v-if="g.rows.length" class="divide-y divide-border overflow-hidden rounded-card border border-border bg-card">
        <ScheduleRow
          v-for="s in g.rows"
          :key="s.id"
          :schedule="s"
          :project-name="projectName(s.project_id)"
          :selected="s.id === selectedId"
          :toggling="toggling.has(s.id)"
          :running="running.has(s.id)"
          :now="now"
          @open="emit('open', s.id, $event)"
          @toggle="emit('toggle', s)"
          @run-now="emit('run-now', s)"
          @show-errors="emit('show-errors', s.id)"
        />
      </div>
    </section>
  </div>
</template>
