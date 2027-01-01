<script setup lang="ts">
// The one "configuration problems found" popup (mounted once in App.vue). It
// lists every new issue of automatic scans (any severity), waits while another
// dialog is open and stays shut on /health. Resolve and Ignore mark the issues
// seen; Later (also Esc, X, backdrop) brings them back after a snooze.
import { computed, nextTick, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useI18n } from 'vue-i18n'
import { Badge, Button, Modal, SectionLabel } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { usePrompt } from '@/composables/usePrompt'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import {
  groupIssues, HEALTH_PATH, issueKeys, popupCountLine, popupReady, popupRows, popupTarget, seenOnPage, SEVERITY_TONE,
  type HealthIssue,
} from '@/lib/configHealth'
import { useConfigHealthStore } from '@/stores/configHealth'
import { useProjectsStore } from '@/stores/projects'

const { t, te } = useI18n()
const route = useRoute()
const router = useRouter()
const store = useConfigHealthStore()
const projectsStore = useProjectsStore()
const confirmState = useConfirm().state
const promptState = usePrompt().state
const impactState = useImpactConfirm().state

const otherOpen = computed(() => confirmState.open || promptState.open || impactState.open)
const open = computed(() => popupReady(store.popup.pending, store.issues) && !otherOpen.value && route.path !== HEALTH_PATH)
const rows = computed(() => popupRows(store.popup.pending, store.issues))
const groups = computed(() => groupIssues(rows.value, projectsStore.projects))
const countLine = computed(() => popupCountLine(rows.value, (severity, n) => t(`configHealth.popup.count.${severity}`, { n }, n)))

// The pending array itself (a new one on every merge), so a second batch on the page is marked too.
watch([() => store.popup.pending, () => route.path], ([pending, path]) => {
  if (seenOnPage(pending, path)) store.markPopupSeen()
})

function groupName(projectId: string | null): string {
  if (projectId === null) return t('configHealth.group.app')
  return projectsStore.projects.find((p) => p.id === projectId)?.name ?? t('configHealth.group.unknownProject', { id: projectId })
}

function title(issue: HealthIssue): string {
  const k = issueKeys(issue, (key) => te(key)).title
  return t(k.key, k.params)
}

// Enter resolves: the primary button takes the focus.
const resolveBtn = ref<{ $el?: HTMLElement } | null>(null)
watch(open, async (isOpen) => {
  if (!isOpen) return
  await nextTick()
  resolveBtn.value?.$el?.focus()
})

function resolve() {
  // Read before marking seen: the rows come from the pending ids.
  const target = popupTarget(rows.value)
  store.markPopupSeen()
  router.push(target).catch((e) => {
    console.warn('[configHealth] open /health failed', e)
  })
}
</script>

<template>
  <Modal :open="open" :title="t('configHealth.popup.title')" size="md" scroll-body @close="store.snoozePopup()">
    <div class="space-y-3 px-4 py-4">
      <p class="text-sm text-muted-foreground">{{ t('configHealth.popup.lead') }}</p>
      <p class="text-sm font-medium">{{ countLine }}</p>
      <div v-for="group in groups" :key="group.projectId ?? ''">
        <SectionLabel as="h4">{{ groupName(group.projectId) }}</SectionLabel>
        <ul class="mt-1 space-y-1">
          <li v-for="issue in group.issues" :key="issue.id" class="flex items-start gap-2 text-sm">
            <Badge :tone="SEVERITY_TONE[issue.severity]" class="shrink-0">{{ t(`configHealth.severity.${issue.severity}`) }}</Badge>
            <span class="min-w-0 break-words">{{ title(issue) }}</span>
          </li>
        </ul>
      </div>
    </div>
    <template #footer>
      <div class="flex w-full flex-wrap justify-end gap-2">
        <Button variant="ghost" :title="t('configHealth.popup.ignoreTitle')" @click="store.markPopupSeen()">
          {{ t('configHealth.popup.ignore') }}
        </Button>
        <Button variant="outline" :title="t('configHealth.popup.laterTitle')" @click="store.snoozePopup()">
          {{ t('configHealth.popup.later') }}
        </Button>
        <Button ref="resolveBtn" @click="resolve">{{ t('configHealth.popup.handle') }}</Button>
      </div>
    </template>
  </Modal>
</template>
