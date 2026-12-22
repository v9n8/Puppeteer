<script setup lang="ts">
// The backup's accounts that still have to sign in on this machine (logins never travel), each
// with the sign-in flow of its own settings screen: Claude / Codex run their CLI login, Azure its
// browser `az login`.
import { reactive } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import AccountLoginProgress from '@/components/settings/AccountLoginProgress.vue'
import { useAccountLogin } from '@/components/settings/useAccountLogin'
import { backendErrorText } from '@/lib/backendError'
import { accountKey } from '@/lib/engineAccounts'
import { signInKindKey, type AccountToSignIn } from '@/lib/settingsBackup'
import { useAzureAccountsStore } from '@/stores/azureAccounts'

defineProps<{ items: AccountToSignIn[] }>()
const { t } = useI18n()
const login = useAccountLogin()
const azure = useAzureAccountsStore()

interface AzureRun { state: 'running' | 'done' | 'failed'; error: string | null }
const azureRuns = reactive<Record<string, AzureRun>>({})

function cliRun(item: AccountToSignIn) {
  return item.kind === 'azure' ? undefined : login.runs[accountKey(item.kind, item.id)]
}

function isRunning(item: AccountToSignIn) {
  return (item.kind === 'azure' ? azureRuns[item.id] : cliRun(item))?.state === 'running'
}

function isDone(item: AccountToSignIn) {
  return (item.kind === 'azure' ? azureRuns[item.id] : cliRun(item))?.state === 'done'
}

async function signInAzure(id: string) {
  const run = reactive<AzureRun>({ state: 'running', error: null })
  azureRuns[id] = run
  try {
    // The store refetches after the login; the account's own flag says whether it took.
    await azure.login(id)
    // A failed refetch leaves the old flag: say why instead of "not signed in".
    if (azure.error) {
      run.state = 'failed'
      run.error = azure.error
      return
    }
    const signedIn = azure.accounts.find((a) => a.id === id)?.logged_in ?? false
    run.state = signedIn ? 'done' : 'failed'
    if (!signedIn) run.error = t('settings.accounts.login.notSignedIn')
  } catch (e) {
    run.state = 'failed'
    run.error = backendErrorText(e, t)
  }
}

function signIn(item: AccountToSignIn) {
  if (item.kind === 'azure') void signInAzure(item.id)
  else void login.start(item.kind, item.id)
}
</script>

<template>
  <div class="space-y-1.5">
    <p class="text-2xs font-medium">{{ t('settings.backup.report.signInTitle') }}</p>
    <ul class="space-y-1.5">
      <li v-for="item in items" :key="`${item.kind}:${item.id}`" class="space-y-1.5">
        <div class="flex items-center gap-2 text-xs">
          <span class="shrink-0 text-muted-foreground">{{ t(signInKindKey(item.kind)) }}</span>
          <span class="min-w-0 flex-1 truncate" :title="item.label">{{ item.label }}</span>
          <span v-if="isDone(item)" class="flex shrink-0 items-center gap-1 text-2xs text-success">
            <Check class="h-3 w-3" />
            {{ t('settings.accounts.login.signedIn') }}
          </span>
          <Button v-else variant="outline" size="xs" :disabled="isRunning(item)" @click="signIn(item)">
            {{ t('settings.accounts.add.signIn') }}
          </Button>
        </div>
        <template v-if="item.kind !== 'azure'">
          <AccountLoginProgress
            v-if="cliRun(item) && cliRun(item)!.state !== 'cancelled'"
            :kind="item.kind"
            :run="cliRun(item)!"
            @submit-code="login.submitCode(item.id, $event)"
            @use-device-code="login.start(item.kind, item.id, true)"
            @retry="login.start(item.kind, item.id, cliRun(item)!.deviceAuth)"
          />
        </template>
        <p v-else-if="azureRuns[item.id]?.error" class="text-2xs text-destructive">{{ azureRuns[item.id].error }}</p>
      </li>
    </ul>
  </div>
</template>
