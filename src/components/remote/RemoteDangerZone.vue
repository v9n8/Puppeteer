<script setup lang="ts">
// Settings › Danger zone, last on the tab: "Revoke all" (every phone signed out, their
// notifications stopped, the master password cleared) and deleting the relay token
// (this computer stops connecting; the screen goes back to the intro). Both ask first.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useConfirm } from '@/composables/useConfirm'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { logIgnored } from '@/lib/globalErrors'
import { errorText } from '@/lib/featureGate'

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()
const store = useRemoteControlStore()

const busy = ref(false)
const hasToken = computed(() => store.status?.has_auth_token ?? false)

async function revokeAll() {
  if (busy.value) return
  const consequences = [
    t('remote.revoke.signOut'),
    t('remote.revoke.notifications'),
    ...(store.status?.has_master_password ? [t('remote.revoke.password')] : []),
  ]
  const ok = await confirm({
    title: t('remote.revoke.title'),
    message: [t('remote.revoke.intro'), ...consequences.map((c) => `• ${c}`)].join('\n'),
    confirmLabel: t('remote.revoke.confirm'),
    variant: 'destructive',
  })
  if (!ok) return
  busy.value = true
  try {
    const result = await store.revokeAll()
    toast.success(t(result.cleared_master_password
      ? 'remote.settingsTab.danger.revokedWithPassword'
      : 'remote.settingsTab.danger.revoked'))
  } catch (e) {
    toastError(e, { fallback: t('remote.revoke.failed', { error: errorText(e, t) }) })
    // Steps that did finish still changed the state: show it.
    store.refreshStatus().catch((err) => logIgnored('remote.revokeAll.refresh', err))
  } finally {
    busy.value = false
  }
}

async function deleteToken() {
  if (busy.value) return
  const ok = await confirm({
    title: t('remote.settingsTab.danger.confirmDeleteToken.title'),
    message: t('remote.settingsTab.danger.confirmDeleteToken.message'),
    confirmLabel: t('remote.settingsTab.danger.confirmDeleteToken.confirmLabel'),
    variant: 'destructive',
  })
  if (!ok) return
  busy.value = true
  try {
    await store.clearAuthToken()
    toast.success(t('remote.settingsTab.danger.tokenDeleted'))
  } catch (e) {
    toastError(e, { summary: t('remote.settingsTab.danger.deleteTokenFailed') })
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <section class="space-y-4 rounded-card border border-destructive/50 p-4">
    <h2 class="text-sm font-semibold text-destructive">{{ t('remote.settingsTab.groups.danger') }}</h2>
    <div class="flex flex-wrap items-center justify-between gap-3">
      <p class="min-w-0 flex-1 text-xs text-muted-foreground">{{ t('remote.settingsTab.danger.revokeAllHint') }}</p>
      <Button variant="destructive" :disabled="busy" @click="revokeAll">{{ t('remote.settingsTab.danger.revokeAll') }}</Button>
    </div>
    <div v-if="hasToken" class="flex flex-wrap items-center justify-between gap-3 border-t border-border/60 pt-4">
      <p class="min-w-0 flex-1 text-xs text-muted-foreground">{{ t('remote.settingsTab.danger.deleteTokenHint') }}</p>
      <Button variant="destructive" :disabled="busy" @click="deleteToken">{{ t('remote.settingsTab.danger.deleteToken') }}</Button>
    </div>
  </section>
</template>
