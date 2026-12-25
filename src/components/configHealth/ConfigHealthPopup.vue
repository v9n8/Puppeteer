<script setup lang="ts">
// The one "configuration problems found" popup (mounted once in App.vue). It
// lists the new errors of automatic scans, waits while another dialog is open,
// and every way out (either button, Esc, backdrop) marks its errors seen.
import { computed, nextTick, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { useI18n } from 'vue-i18n'
import { XCircle } from 'lucide-vue-next'
import { Button, Modal } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { usePrompt } from '@/composables/usePrompt'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { issueKeys, popupReady, popupSummary, type HealthIssue } from '@/lib/configHealth'
import { useConfigHealthStore } from '@/stores/configHealth'
import { useProjectsStore } from '@/stores/projects'

const POPUP_ROWS = 5

const { t, te } = useI18n()
const router = useRouter()
const store = useConfigHealthStore()
const projectsStore = useProjectsStore()
const confirmState = useConfirm().state
const promptState = usePrompt().state
const impactState = useImpactConfirm().state

const otherOpen = computed(() => confirmState.open || promptState.open || impactState.open)
const open = computed(() => popupReady(store.popup.pending, store.issues, store.scanning) && !otherOpen.value)
const summary = computed(() => popupSummary(store.popup.pending, store.issues, projectsStore.projects, POPUP_ROWS))

function groupName(projectId: string | null): string {
  if (projectId === null) return t('configHealth.group.app')
  return projectsStore.projects.find((p) => p.id === projectId)?.name ?? t('configHealth.group.unknownProject', { id: projectId })
}

function title(issue: HealthIssue): string {
  const k = issueKeys(issue, (key) => te(key)).title
  return t(k.key, k.params)
}

// Enter opens the page: the primary button takes the focus.
const openBtn = ref<{ $el?: HTMLElement } | null>(null)
watch(open, async (isOpen) => {
  if (!isOpen) return
  await nextTick()
  openBtn.value?.$el?.focus()
})

function openPage() {
  store.closePopup()
  router.push('/health').catch(() => {})
}
</script>

<template>
  <Modal :open="open" :title="t('configHealth.popup.title')" size="md" @close="store.closePopup()">
    <div class="space-y-3 px-4 py-4">
      <p class="text-sm text-muted-foreground">{{ t('configHealth.popup.lead') }}</p>
      <div v-for="group in summary.groups" :key="group.projectId ?? ''">
        <p class="text-2xs font-semibold uppercase tracking-wider text-muted-foreground">{{ groupName(group.projectId) }}</p>
        <ul class="mt-1 space-y-1">
          <li v-for="issue in group.issues" :key="issue.id" class="flex items-start gap-2 text-sm">
            <XCircle class="mt-0.5 h-4 w-4 shrink-0 text-destructive" aria-hidden="true" />
            <span class="min-w-0 break-words">{{ title(issue) }}</span>
          </li>
        </ul>
      </div>
      <p v-if="summary.hidden > 0" class="text-xs text-muted-foreground">
        {{ t('configHealth.popup.more', { n: summary.hidden }, summary.hidden) }}
      </p>
    </div>
    <template #footer>
      <div class="flex w-full flex-wrap justify-end gap-2">
        <Button variant="outline" @click="store.closePopup()">{{ t('configHealth.popup.later') }}</Button>
        <Button ref="openBtn" @click="openPage">{{ t('configHealth.popup.open') }}</Button>
      </div>
    </template>
  </Modal>
</template>
