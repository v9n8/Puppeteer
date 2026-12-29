<script setup lang="ts">
// The end of one worktree script run's log (read by run id: the backend owns the path).
// Opened from the worker card's setup line.
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner, Modal } from '@/components/ui'
import { backendErrorText } from '@/lib/backendError'
import { invoke } from '@/lib/tauri'
import { CMD_WORKTREE_SCRIPT_LOG, type ScriptLog } from '@/lib/worktreeScripts'

const props = defineProps<{ open: boolean; runId: string | null; title: string }>()
const emit = defineEmits<{ close: [] }>()

const { t } = useI18n()
const log = ref<ScriptLog | null>(null)
const error = ref<string | null>(null)

watch(
  () => [props.open, props.runId] as const,
  async ([open, id]) => {
    log.value = null
    error.value = null
    if (!open || !id) return
    try {
      log.value = await invoke<ScriptLog>(CMD_WORKTREE_SCRIPT_LOG, { id })
    } catch (e) {
      error.value = backendErrorText(e, t)
    }
  },
  { immediate: true },
)
</script>

<template>
  <Modal :open="open" :title="title" size="wide" scroll-body @close="emit('close')">
    <Banner v-if="error" tone="destructive" live>{{ error }}</Banner>
    <template v-else-if="log">
      <p v-if="log.truncated" class="mb-1 text-2xs text-muted-foreground">{{ t('processes.worktreeScripts.logTruncated') }}</p>
      <pre class="max-h-[60vh] overflow-auto rounded bg-muted/50 p-2 font-mono text-2xs whitespace-pre-wrap">{{
        log.text || t('processes.worktreeScripts.logEmpty')
      }}</pre>
    </template>
  </Modal>
</template>
