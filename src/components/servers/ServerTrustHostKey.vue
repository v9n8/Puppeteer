<script setup lang="ts">
// "Trust new host key", shown by ServerDiagnosis when a test failed because
// the server's host key changed. Reads the key the server presents now, shows
// it next to the known one with a warning (Cancel focused, so Enter keeps the
// safe choice), and only then hands the confirmed fingerprint to the host
// (ServersView), which replaces the old known_hosts entry and tests again like
// the Test button, so the result lands even if this tab closes meanwhile. The
// backend refuses when the key changed since this preview, and refuses
// everything while the VPS module is off.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ShieldCheck } from 'lucide-vue-next'
import { Button, Spinner } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useFeaturesStore } from '@/stores/features'
import { useServersStore } from '@/stores/servers'

const props = withDefaults(defineProps<{ serverId: string; testing?: boolean }>(), { testing: false })

const emit = defineEmits<{
  /** The user confirmed `expected` for this server: trust it and test again. */
  trust: [serverId: string, expected: string]
}>()

const { t } = useI18n()
const store = useServersStore()
const features = useFeaturesStore()
const { confirm } = useConfirm()
const { toastError } = useFeatureErrorToast()

const locked = computed(() => !features.isOn('infra_access.vps'))
const busy = ref(false)

/** The known and the presented fingerprint; null (after a toast) when either read failed. */
async function readKeys(id: string): Promise<{ known: string | null; presented: string } | null> {
  try {
    const [current, preview] = await Promise.all([store.hostKey(id), store.previewNewHostKey(id)])
    return { known: current.known_fingerprint, presented: preview.fingerprint }
  } catch (e) {
    toastError(e, { summary: t('servers.security.trust.previewFailed') })
    return null
  }
}

async function trust() {
  if (busy.value || locked.value || props.testing) return
  const id = props.serverId
  busy.value = true
  try {
    const keys = await readKeys(id)
    if (!keys) return
    const { known, presented } = keys
    const ok = await confirm({
      title: t('servers.security.trust.title'),
      message: t('servers.security.trust.warning'),
      confirmLabel: t('servers.security.trust.confirm'),
      variant: 'destructive',
      focusCancel: true,
      details: [{
        title: t('servers.security.trust.compare'),
        sections: [
          { label: t('servers.security.trust.old'), items: [{ text: known ?? t('servers.security.trust.noOld') }] },
          { label: t('servers.security.trust.new'), items: [{ text: presented }] },
        ],
      }],
    })
    if (ok) emit('trust', id, presented)
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div class="flex flex-wrap items-center gap-2">
    <Button
      variant="outline"
      size="xs"
      :disabled="locked || busy || testing"
      :title="locked ? t('servers.security.trust.locked') : undefined"
      @click="trust"
    >
      <Spinner v-if="busy" size="xs" />
      <ShieldCheck v-else class="h-3 w-3" />
      {{ t('servers.security.trust.button') }}
    </Button>
    <!-- A disabled button shows no tooltip on every platform, so the reason is visible text. -->
    <span v-if="features.loaded && locked" class="text-2xs text-muted-foreground">{{ t('servers.security.trust.locked') }}</span>
  </div>
</template>
