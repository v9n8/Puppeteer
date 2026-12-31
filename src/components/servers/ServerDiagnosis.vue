<script setup lang="ts">
// Outcome of a server's connection test in the Overview tab: the test just
// run, else the reason the last failed test stored (so it survives a restart).
// A failure says what went wrong and how to fix it, by code; ssh's own
// (redacted) message sits under "Technical details".
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { CheckCircle2, Copy, XCircle } from 'lucide-vue-next'
import { Banner, Button } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { diagnosisView } from '@/lib/serverDiagnosis'
import type { TestConnectionResult, VpsServer } from '@/stores/servers'

const props = defineProps<{
  server: VpsServer
  testResult: TestConnectionResult | null
}>()

defineSlots<{
  /** Action for a changed host key (trust the new key); empty until it exists. */
  'host-key-action'?: () => unknown
}>()

const { t } = useI18n()
const { toast } = useToast()

const view = computed(() => diagnosisView(props.testResult, props.server))
const diagnosis = computed(() => (view.value?.kind === 'failed' ? view.value.diagnosis : null))
const target = computed(() => ({ user: props.server.username, host: props.server.host, port: props.server.port }))

async function copyCommand() {
  const command = diagnosis.value?.command
  if (!command) return
  try {
    await navigator.clipboard.writeText(command)
    toast.success(t('servers.diagnosis.commandCopied'))
  } catch (e) {
    toast.error(t('common.copyFailed'), undefined, undefined, backendErrorText(e, t))
  }
}
</script>

<template>
  <Banner v-if="view?.kind === 'ok'" tone="success" :icon="CheckCircle2" :live="testResult != null">
    {{ t('servers.diagnosis.ok') }}
  </Banner>
  <Banner v-else-if="view?.kind === 'error'" tone="destructive" :icon="XCircle" :live="testResult != null">
    {{ view.message }}
  </Banner>
  <!-- Announced only for a fresh result: opening the tab on a stored reason stays silent. -->
  <Banner v-else-if="diagnosis" tone="destructive" :icon="XCircle" :live="testResult != null">
    <div class="flex flex-col gap-1.5">
      <p>
        <span class="font-medium">{{ t(diagnosis.titleKey) }}</span>
        —
        {{ t(diagnosis.explainKey, target) }}
      </p>
      <p class="text-muted-foreground">
        {{ t('servers.diagnosis.howToFix') }} {{ t(diagnosis.fixKey, target) }}
      </p>
      <div v-if="diagnosis.command" class="flex items-center gap-2">
        <code class="min-w-0 flex-1 truncate rounded bg-muted px-1.5 py-0.5 font-mono text-2xs">{{ diagnosis.command }}</code>
        <Button variant="outline" size="xs" class="shrink-0" @click="copyCommand">
          <Copy class="h-3 w-3" />
          {{ t('common.copy') }}
        </Button>
      </div>
      <slot v-if="diagnosis.code === 'host_key_changed'" name="host-key-action" />
      <details v-if="diagnosis.detail" class="rounded-md border border-border bg-muted/40">
        <summary class="cursor-pointer select-none px-2 py-1 text-2xs text-muted-foreground focus:outline-none focus-visible:ring-2 focus-visible:ring-ring">
          {{ t('servers.diagnosis.technicalDetails') }}
        </summary>
        <pre class="max-h-60 overflow-auto whitespace-pre-wrap break-words px-2 pb-2 font-mono text-2xs text-foreground/80">{{ diagnosis.detail }}</pre>
      </details>
    </div>
  </Banner>
</template>
