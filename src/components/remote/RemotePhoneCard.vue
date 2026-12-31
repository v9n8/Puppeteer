<script setup lang="ts">
// The paired phone: what it does now (controlling a Session, or paired and able to come
// back without a code), "Disconnect for now" while it is signed in, and "Pair another
// phone", which signs it out first so the screen goes back to the pairing panel.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Smartphone } from 'lucide-vue-next'
import { Button, Card } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useConfirm } from '@/composables/useConfirm'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { useRunsStore } from '@/stores/runs'
import { useProjectsStore } from '@/stores/projects'
import { controlledRunId } from '@/lib/remoteScreen'
import { idleLeft } from '@/lib/remotePairing'
import { resolveRunProjects } from '@/lib/runReconcile'
import { logIgnored } from '@/lib/globalErrors'

defineProps<{ paused: boolean }>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()
const store = useRemoteControlStore()
const runs = useRunsStore()
const projects = useProjectsStore()

const busy = ref(false)
const status = computed(() => store.status)
const runId = computed(() => (status.value ? controlledRunId(status.value) : null))
// Looked up once per run id; still unknown after that reads "this computer", never an id.
const lookedUp = new Set<string>()

watch(runId, async (id) => {
  if (!id || runs.runMeta.has(id) || lookedUp.has(id)) return
  lookedUp.add(id)
  try {
    if (!projects.projects.length) await projects.fetchProjects()
    await resolveRunProjects(
      [id], (r) => runs.runMeta.get(r)?.project_id, projects.projects.map((p) => p.id), (p) => runs.refreshMeta(p),
    )
  } catch (e) {
    // Not "unknown" yet: the next run change or a remount tries again.
    lookedUp.delete(id)
    logIgnored('remote.phoneCard.sessionName', e)
  }
}, { immediate: true })

const line = computed(() => {
  const s = status.value
  if (!s) return ''
  if (s.session_authenticated) {
    const name = runId.value ? runs.runMeta.get(runId.value)?.title : null
    return name ? t('remote.overview.phone.controlling', { name }) : t('remote.overview.phone.controllingUnnamed')
  }
  // Re-read on every status refresh (at least every 8 s): minutes are its smallest unit.
  const left = idleLeft((s.session_idle_expires_at ?? 0) - Math.floor(Date.now() / 1000))
  return t('remote.session.pairedIdle', { time: t(left.key, left.params) })
})

async function disconnect() {
  if (busy.value) return
  busy.value = true
  try {
    await store.kickController()
    toast.success(t('remote.overview.toast.disconnected'))
  } catch (e) {
    toastError(e, { summary: t('remote.overview.toast.disconnectFailed') })
  } finally {
    busy.value = false
  }
}

async function pairAnother() {
  if (busy.value) return
  const ok = await confirm({
    title: t('remote.session.confirmPairAnother.title'),
    message: t('remote.session.confirmPairAnother.message'),
    confirmLabel: t('remote.session.confirmPairAnother.confirmLabel'),
    variant: 'destructive',
  })
  if (!ok) return
  busy.value = true
  try {
    // With no phone left the screen shows the pairing panel, which makes the new link.
    await store.endSession()
  } catch (e) {
    toastError(e, { summary: t('remote.overview.toast.pairAnotherFailed') })
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Card body-class="p-4">
    <template #header>
      <Smartphone aria-hidden="true" class="h-4 w-4 text-primary" />
      <h2 class="text-sm font-semibold">{{ t('remote.overview.phone.title') }}</h2>
    </template>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <p class="min-w-0 break-words text-sm text-foreground">{{ line }}</p>
      <div class="flex shrink-0 items-center gap-2">
        <Button
          v-if="status?.session_authenticated"
          variant="outline"
          :disabled="busy"
          :title="t('misc.remoteIndicator.disconnectHint')"
          @click="disconnect"
        >
          {{ t('misc.remoteIndicator.disconnect') }}
        </Button>
        <Button v-if="!paused" variant="outline" :disabled="busy" @click="pairAnother">
          {{ t('remote.session.pairAnother') }}
        </Button>
      </div>
    </div>
  </Card>
</template>
