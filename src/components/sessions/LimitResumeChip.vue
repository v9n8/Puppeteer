<script setup lang="ts">
// TR-06: "Will continue at HH:MM" while the session is armed to continue after
// its quota resets, with Cancel. The notice that armed it is gone once closed,
// so this is where the arm stays visible. State: `get_limit_resume`; any
// change (armed, sent, skipped, cancelled by a send) comes as
// `limit_resume:changed` (src-tauri/src/runs/limit_resume.rs).
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { AlarmClock, X } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { timeLabel, type LimitResumeInfo } from '@/lib/limitResume'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'

const props = defineProps<{ runId: string }>()

const { t, locale } = useI18n()
const { toastError } = useFeatureErrorToast()
const info = ref<LimitResumeInfo | null>(null)
const time = computed(() => timeLabel(info.value?.resume_at, locale.value))

async function load() {
  const runId = props.runId
  const got = await invoke<LimitResumeInfo>('get_limit_resume', { runId }).catch(() => null)
  if (runId === props.runId) info.value = got
}

async function cancel() {
  try {
    await invoke('cancel_limit_resume', { runId: props.runId })
    info.value = null
  } catch (e) {
    toastError(e, { summary: t('errors.session.limitResumeCancelFailed') })
  }
}

watch(() => props.runId, () => { info.value = null; void load() }, { immediate: true })

let unlisten: UnlistenFn | null = null
let unmounted = false
onMounted(async () => {
  const off = await listen<{ run_id?: string }>('limit_resume:changed', (e) => {
    if (e.payload?.run_id === props.runId) void load()
  }).catch(() => null)
  if (unmounted) off?.()
  else unlisten = off
})
onBeforeUnmount(() => {
  unmounted = true
  unlisten?.()
})
</script>

<template>
  <span
    v-if="info?.resume_at && time"
    class="inline-flex h-7 min-w-0 items-center gap-1 rounded-sm border border-input bg-card pl-2 pr-0.5 text-2xs text-foreground"
    :title="t('limitResume.willContinueTitle')"
  >
    <AlarmClock class="h-3 w-3 shrink-0 text-muted-foreground" />
    <span class="truncate">{{ t('limitResume.willContinue', { time }) }}</span>
    <Button
      variant="ghost"
      size="xs"
      class="h-6 gap-0.5 px-1.5 font-normal text-muted-foreground"
      :aria-label="t('limitResume.cancel')"
      @click="cancel"
    >
      <X class="h-3 w-3" />
      {{ t('limitResume.cancel') }}
    </Button>
  </span>
</template>
