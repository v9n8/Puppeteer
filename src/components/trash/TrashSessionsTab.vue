<script setup lang="ts">
// Trash tab "Sessions & projects": sessions and projects deleted from History /
// Projects, grouped by project (lib/trash). Restore brings them back; a
// permanent delete (purge) removes logs, transcripts and links for good.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { InfoTip } from '@/components/ui'
import TrashGroupCard from '@/components/trash/TrashGroupCard.vue'
import type { TrashActions } from '@/components/trash/useTrashActions'
import { invoke } from '@/lib/tauri'
import {
  groupActionTargets,
  initialOpenGroups,
  sessionsLost,
  type TrashEntry,
  type TrashGroup,
  type TrashRun,
  type TrashSession,
} from '@/lib/trash'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'

const props = defineProps<{
  groups: TrashGroup[]
  /** `groups` narrowed to the applied search. */
  entries: TrashEntry[]
  /** The applied search text. */
  query: string
  labelOf: (run: TrashRun) => string
  actions: TrashActions
}>()

const { t } = useI18n()
const router = useRouter()
const { confirm } = useConfirm()
const { toast } = useToast()
const { act, purgeRuns, toastPurged } = props.actions

const searching = computed(() => props.query.trim() !== '')
const matchedSessions = computed(() => props.entries.reduce((n, e) => n + e.group.sessions.length, 0))

function sessionCount(count: number): string {
  return t('trash.sessionCount', { count }, count)
}

// Which blocks are open is a per-viewer convenience: by project id, the first
// block open until the viewer chooses.
const OPEN_KEY = 'puppeteer.trashOpenGroups'
function loadOpen(): Record<string, boolean> | null {
  try {
    const raw = JSON.parse(localStorage.getItem(OPEN_KEY) ?? 'null')
    return raw && typeof raw === 'object' ? raw : null
  } catch {
    return null
  }
}
const storedOpen = ref<Record<string, boolean> | null>(loadOpen())
const openIds = computed(() => initialOpenGroups(props.groups, storedOpen.value))
/** While searching every block with a result is open; the chevron can still fold one until the text changes. */
const foldedWhileSearching = ref(new Set<string>())
watch(() => props.query, () => (foldedWhileSearching.value = new Set()))
function isOpen(id: string): boolean {
  return searching.value ? !foldedWhileSearching.value.has(id) : openIds.value.has(id)
}
function toggleGroup(id: string) {
  if (searching.value) {
    const next = new Set(foldedWhileSearching.value)
    if (!next.delete(id)) next.add(id)
    foldedWhileSearching.value = next
    return
  }
  storedOpen.value = { ...storedOpen.value, [id]: !openIds.value.has(id) }
  try {
    localStorage.setItem(OPEN_KEY, JSON.stringify(storedOpen.value))
  } catch {
    /* storage unavailable: the choice lasts for this view only */
  }
}

function restoreSession(group: TrashEntry['full'], session: TrashSession) {
  void act(async () => {
    if (group.projectTrashed && !(await confirm({
      title: t('trash.confirm.restoreWithProjectTitle'),
      message: t('trash.confirm.restoreWithProjectMessage', { name: group.project.name }),
      confirmLabel: t('trash.restore'),
      variant: 'primary',
    }))) return
    const outcome = await invoke<{ run_ids: string[]; project_restored: boolean }>('restore_run', { runId: session.run.id })
    toast.success(outcome.project_restored ? t('trash.toast.restoredWithProject', { name: group.project.name }) : t('trash.toast.restored'))
  })
}

function purgeSession(session: TrashSession) {
  void act(async () => {
    const count = sessionsLost(session.run)
    if (!(await confirm({
      title: t('trash.confirm.purgeTitle'),
      message: t('trash.confirm.purgeSessionMessage', { label: props.labelOf(session.run), count }, count),
      confirmLabel: t('trash.purge'),
    }))) return
    toastPurged(await purgeRuns([session.run.id]), t('trash.toast.purged'))
  })
}

function restoreGroup(entry: TrashEntry) {
  void act(async () => {
    const group = entry.full
    const targets = groupActionTargets(group, entry.matched)
    if (targets.wholeProject) {
      await invoke('restore_project', { id: group.project.id })
      toast.success(t('trash.toast.projectRestored', { name: group.project.name }))
      return
    }
    // Restoring a session of a trashed project restores the project too (restore_run).
    if (targets.partial && group.projectTrashed && !(await confirm({
      title: t('trash.confirm.restoreWithProjectTitle'),
      message: t('trash.confirm.restoreMatchedMessage', {
        count: targets.sessions.length,
        name: group.project.name,
        others: targets.restoredWithProject,
      }, targets.sessions.length),
      confirmLabel: t('trash.restore'),
      variant: 'primary',
    }))) return
    for (const s of targets.sessions) await invoke('restore_run', { runId: s.run.id })
    toast.success(t('trash.toast.groupRestored', { count: targets.sessions.length }, targets.sessions.length))
  })
}

function purgeGroup(entry: TrashEntry) {
  void act(async () => {
    const group = entry.full
    const targets = groupActionTargets(group, entry.matched)
    const count = targets.purgeCount
    const name = group.project.name
    const message = targets.partial
      ? t('trash.confirm.purgeMatchedMessage', {
          count: targets.sessions.length,
          query: props.query.trim(),
          name,
          remaining: targets.remaining,
        }, targets.sessions.length)
      : group.projectTrashed
        ? t('trash.confirm.purgeProjectMessage', { name, count }, count)
        : t('trash.confirm.purgeGroupMessage', { name, count }, count)
    if (!(await confirm({
      title: t('trash.confirm.purgeTitle'),
      message,
      confirmLabel: t('trash.purge'),
    }))) return
    const leftover = targets.wholeProject
      ? await invoke<string[]>('purge_project', { id: group.project.id })
      : await purgeRuns(targets.sessions.map((s) => s.run.id))
    toastPurged(leftover, t('trash.toast.purged'))
  })
}

function openProject(group: TrashEntry['full']) {
  if (!group.projectTrashed) void router.push(`/projects/${group.project.id}`)
}
</script>

<template>
  <p v-if="searching" class="text-sm text-muted-foreground" role="status">
    <template v-if="entries.length === 0">
      {{ t('trash.search.none', { query: query.trim() }) }}
      <span class="block text-xs">{{ t('trash.search.scope') }}</span>
    </template>
    <template v-else>
      {{ t('trash.search.found', { sessions: sessionCount(matchedSessions), projects: t('trash.projectCount', { count: entries.length }, entries.length), query: query.trim() }) }}
      <InfoTip :text="t('trash.search.hint')" />
    </template>
  </p>
  <p v-else-if="groups.length === 0" class="text-sm text-muted-foreground">{{ t('trash.emptyTab.sessions') }}</p>

  <TrashGroupCard
    v-for="entry in entries"
    :key="entry.full.project.id"
    :entry="entry"
    :query="query"
    :open="isOpen(entry.full.project.id)"
    :busy="actions.busy.value"
    :label-of="labelOf"
    @toggle="toggleGroup(entry.full.project.id)"
    @open-project="openProject(entry.full)"
    @restore-group="restoreGroup(entry)"
    @purge-group="purgeGroup(entry)"
    @restore-session="restoreSession(entry.full, $event)"
    @purge-session="purgeSession($event)"
  />
</template>
