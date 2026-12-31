<script setup lang="ts">
// Overview tab of a saved server's detail (ServerDetail): its address with a
// Copy SSH quick action, the stored status and how old the last check is, the
// Test button and the outcome of the last test (ServerDiagnosis), with "Trust new
// host key" when the host key changed. A server just created with "Save & test"
// then points to the Projects tab once its test passes.
// Tests and copies go through the shell / host (emits), like before the tabs.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowRight, Copy, Plug } from 'lucide-vue-next'
import { Button, Spinner } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import ServerDiagnosis from '@/components/servers/ServerDiagnosis.vue'
import ServerStatusDot from '@/components/servers/ServerStatusDot.vue'
import ServerTrustHostKey from '@/components/servers/ServerTrustHostKey.vue'
import { serverCheckAge, serverDot, serverStaleAge, serverStatus } from '@/lib/serverRows'
import type { TestConnectionResult, VpsServer } from '@/stores/servers'

const props = withDefaults(
  defineProps<{
    server: VpsServer
    testResult?: TestConnectionResult | null
    testing?: boolean
    suggestProjects?: boolean
    /** The Servers screen's display clock (epoch ms; ServersView ticks it while shown): the age and the stale dot follow it. */
    now: number
  }>(),
  { testResult: null, testing: false, suggestProjects: false },
)

const emit = defineEmits<{
  test: []
  copySsh: []
  openProjects: []
  trustHostKey: [serverId: string, expected: string]
}>()

const { t } = useI18n()

const dot = computed(() =>
  serverDot(serverStatus(props.server), props.testing, serverStaleAge(props.server, props.now, t)),
)
// The age already follows on this line: a stale dot is named just "Stale" here.
const statusLabel = computed(() => (dot.value.tone === 'stale' ? t('servers.freshness.stale') : t(dot.value.labelKey)))
// The stored check time, not this session's: a server checked yesterday says so.
const lastChecked = computed(() => {
  const age = serverCheckAge(props.server, props.now, t)
  return age !== null ? t('servers.overview.lastChecked', { age }) : t('servers.overview.neverChecked')
})
</script>

<template>
  <DetailSection :title="t('servers.list.testTitle')">
    <div class="flex items-center gap-3">
      <span class="min-w-0 flex-1 truncate font-mono text-xs">{{ server.username }}@{{ server.host }}:{{ server.port }}</span>
      <Button variant="ghost" size="xs" class="shrink-0" @click="emit('copySsh')">
        <Copy class="h-3 w-3" />
        {{ t('servers.detail.copySsh') }}
      </Button>
    </div>
    <div class="flex items-center gap-3">
      <div class="flex min-w-0 flex-1 items-center gap-2 text-xs">
        <ServerStatusDot :dot="dot" />
        <span class="shrink-0 font-medium">{{ statusLabel }}</span>
        <span class="min-w-0 truncate text-2xs text-muted-foreground">{{ lastChecked }}</span>
      </div>
      <Button
        variant="outline"
        size="xs"
        class="shrink-0"
        :disabled="testing"
        :title="t('servers.list.testTitle')"
        @click="emit('test')"
      >
        <Spinner v-if="testing" size="xs" />
        <Plug v-else class="h-3 w-3" />
        {{ testing ? t('servers.editor.testing') : t('servers.detail.test') }}
      </Button>
    </div>
    <ServerDiagnosis :server="server" :test-result="testResult">
      <template #host-key-action>
        <ServerTrustHostKey :server-id="server.id" :testing="testing" @trust="(id, expected) => emit('trustHostKey', id, expected)" />
      </template>
    </ServerDiagnosis>
    <div v-if="suggestProjects && testResult?.ok && !testing">
      <Button variant="ghost" size="xs" @click="emit('openProjects')">
        {{ t('servers.create.linkProject') }}
        <ArrowRight class="h-3 w-3" />
      </Button>
    </div>
  </DetailSection>
</template>
