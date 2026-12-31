<script setup lang="ts">
// Security tab of a saved server's detail: the host-key fingerprint this
// computer's known_hosts holds for it (ssh checks it on every connection).
// Read again when the server changes or after a test, which may have saved the
// first key or a trusted new one. Nothing is read while the VPS module is off.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Copy } from 'lucide-vue-next'
import { Banner, Button, Spinner } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { useFeaturesStore } from '@/stores/features'
import { useServersStore, type VpsServer } from '@/stores/servers'

const props = defineProps<{ server: VpsServer }>()

const { t } = useI18n()
const { toast } = useToast()
const store = useServersStore()
const features = useFeaturesStore()

// The backend refuses the read while the module is off; `isOn` stays false until the tree loads.
const locked = computed(() => !features.isOn('infra_access.vps'))

const fingerprint = ref<string | null>(null)
const error = ref<string | null>(null)
const loading = ref(false)
/** Only the latest read may land: a slower earlier one must not overwrite it. */
let latest = 0

async function load(id: string) {
  const ticket = ++latest
  loading.value = true
  error.value = null
  try {
    const key = await store.hostKey(id)
    if (ticket === latest) fingerprint.value = key.known_fingerprint
  } catch (e) {
    if (ticket !== latest) return
    fingerprint.value = null
    error.value = backendErrorText(e, t)
  } finally {
    if (ticket === latest) loading.value = false
  }
}

watch(
  () => [props.server.id, props.server.last_checked_at, locked.value] as const,
  ([id, , isLocked]) => {
    if (isLocked) {
      latest++
      fingerprint.value = null
      error.value = null
      loading.value = false
      return
    }
    void load(id)
  },
  { immediate: true },
)

async function copyFingerprint() {
  if (!fingerprint.value) return
  try {
    await navigator.clipboard.writeText(fingerprint.value)
    toast.success(t('servers.security.copied'))
  } catch (e) {
    toast.error(t('common.copyFailed'), undefined, undefined, backendErrorText(e, t))
  }
}
</script>

<template>
  <DetailSection :title="t('servers.security.title')" :hint="t('servers.security.hint')" hint-visible>
    <p v-if="locked" class="text-xs text-muted-foreground">
      {{ features.loaded ? t('servers.security.locked') : t('common.loading') }}
    </p>
    <Banner v-else-if="error" tone="destructive">{{ t('servers.security.loadFailed', { error }) }}</Banner>
    <p v-else-if="loading && !fingerprint" class="flex items-center gap-2 text-xs text-muted-foreground">
      <Spinner size="xs" />
      {{ t('common.loading') }}
    </p>
    <div v-else-if="fingerprint" class="space-y-1.5">
      <p class="text-2xs text-muted-foreground">{{ t('servers.security.known') }}</p>
      <div class="flex items-center gap-3">
        <code class="min-w-0 flex-1 break-all rounded bg-muted px-1.5 py-0.5 font-mono text-2xs">{{ fingerprint }}</code>
        <Button variant="outline" size="xs" class="shrink-0" :title="t('servers.security.copy')" @click="copyFingerprint">
          <Copy class="h-3 w-3" />
          {{ t('common.copy') }}
        </Button>
      </div>
    </div>
    <p v-else class="text-xs text-muted-foreground">{{ t('servers.security.none') }}</p>
  </DetailSection>
</template>
