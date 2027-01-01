<script setup lang="ts">
// Config health (/health): every issue the backend's scan found, app-wide first
// then per project, with the fix, the setting to open, and dismiss for warnings
// and info. `?project=<id>` (from a project's card) shows that project only.
import { computed, ref } from 'vue'
import { RouterLink, useRoute, useRouter } from 'vue-router'
import { useI18n } from 'vue-i18n'
import { CheckCircle2, RefreshCw, X } from 'lucide-vue-next'
import { Badge, Button, EmptyState, PageHeader, SegmentedControl, type SegmentedOption } from '@/components/ui'
import ConfigHealthIssueRow from '@/components/configHealth/ConfigHealthIssueRow.vue'
import { counts, filterByProject, filterBySeverity, groupIssues, type HealthIssue, type SeverityFilter } from '@/lib/configHealth'
import { clockText } from '@/lib/projectHealth'
import { logNavError } from '@/lib/globalErrors'
import { useConfigHealthStore } from '@/stores/configHealth'
import { useProjectsStore } from '@/stores/projects'

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const store = useConfigHealthStore()
const projectsStore = useProjectsStore()
// App.vue starts it already; this covers the page being the first screen.
void store.start()

const severity = ref<SeverityFilter>('all')
const severityOptions = computed<SegmentedOption<SeverityFilter>[]>(() =>
  (['all', 'error', 'warn', 'info'] as const).map((value) => ({ value, label: t(`configHealth.filter.${value}`) })))

const total = computed(() => counts(store.issues))
const projectFilter = computed(() => (typeof route.query.project === 'string' && route.query.project) || null)
const groups = computed(() =>
  filterByProject(groupIssues(filterBySeverity(store.issues, severity.value), projectsStore.projects), projectFilter.value))

function projectName(id: string | null): string {
  if (id === null) return t('configHealth.group.app')
  return projectsStore.projects.find((p) => p.id === id)?.name ?? t('configHealth.group.unknownProject', { id })
}

const scannedText = computed(() =>
  store.scannedAt ? t('configHealth.scannedAt', { time: clockText(Date.parse(store.scannedAt)) }) : t('configHealth.notScanned'))
const liveText = computed(() => {
  if (store.scanning) return t('configHealth.live.scanning')
  if (!store.scannedAt) return ''
  return t('configHealth.live.done', { errors: total.value.error, warns: total.value.warn, infos: total.value.info })
})

function clearProject() {
  router.replace({ path: route.path }).catch((err) => logNavError('configHealth.clearProject', err))
}

function openSetting(issue: HealthIssue) {
  if (issue.open_target) router.push(issue.open_target).catch((err) => logNavError('configHealth.openSetting', err))
}
</script>

<template>
  <div class="flex h-full flex-col">
    <PageHeader :title="t('configHealth.title')">
      <template #meta>
        <span class="text-xs text-muted-foreground">{{ scannedText }}</span>
      </template>
      <template #actions>
        <Button variant="outline" size="xs" :disabled="store.scanning" @click="store.scan()">
          <RefreshCw class="h-3.5 w-3.5" :class="store.scanning && 'animate-spin'" />
          {{ t('configHealth.rescan') }}
        </Button>
      </template>
    </PageHeader>

    <p role="status" aria-live="polite" class="sr-only">{{ liveText }}</p>

    <div class="flex-1 overflow-auto p-6">
      <div class="max-w-4xl space-y-4">
        <div class="flex flex-wrap items-center gap-3">
          <SegmentedControl
            v-model="severity"
            :options="severityOptions"
            :stretch="false"
            radio
            :aria-label="t('configHealth.filter.label')"
          />
          <div class="flex flex-wrap items-center gap-2 text-xs">
            <Badge tone="error">{{ t('configHealth.counts.error', { n: total.error }, total.error) }}</Badge>
            <Badge tone="warning">{{ t('configHealth.counts.warn', { n: total.warn }, total.warn) }}</Badge>
            <Badge>{{ t('configHealth.counts.info', { n: total.info }, total.info) }}</Badge>
          </div>
          <div v-if="projectFilter" class="ml-auto flex items-center gap-1">
            <Badge tone="primary">{{ t('configHealth.filtering', { name: projectName(projectFilter) }) }}</Badge>
            <Button variant="ghost" size="icon-xs" :aria-label="t('configHealth.clearFilter')" :title="t('configHealth.clearFilter')" @click="clearProject">
              <X class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>

        <EmptyState
          v-if="groups.length === 0"
          :icon="CheckCircle2"
          :title="store.issues.length === 0 ? t('configHealth.empty') : t('configHealth.emptyFiltered')"
          :hint="store.issues.length === 0 ? t('configHealth.emptyHint') : undefined"
        />

        <section v-for="group in groups" :key="group.projectId ?? ''" :aria-label="projectName(group.projectId)">
          <h2 class="mb-2 text-sm font-semibold">
            <RouterLink
              v-if="group.projectId"
              :to="`/projects/${group.projectId}/settings?section=overview`"
              class="rounded hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              :title="t('configHealth.group.openProject', { name: projectName(group.projectId) })"
            >{{ projectName(group.projectId) }}</RouterLink>
            <template v-else>{{ projectName(null) }}</template>
          </h2>
          <ul class="divide-y divide-border/50 rounded-lg border border-border bg-card">
            <ConfigHealthIssueRow
              v-for="issue in group.issues"
              :key="issue.id"
              :issue="issue"
              :busy="store.busy.has(issue.id)"
              @fix="store.fix(issue)"
              @open="openSetting(issue)"
              @dismiss="store.dismiss(issue)"
            />
          </ul>
        </section>
      </div>
    </div>
  </div>
</template>
