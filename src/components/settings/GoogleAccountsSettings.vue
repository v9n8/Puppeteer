<script setup lang="ts">
// Settings → Connections → Google (Drive + Gmail via OAuth, multi-account).
// The OAuth client (Client ID/Secret) is saved once and reused for every
// account, so adding more accounts only needs a fresh consent — no re-entry.
// Opened from the Connections list on one account (`accountId`), or with none
// on the add form (OAuth client, consent, available tools).
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { backendErrorText } from '@/lib/backendError'
import {
  AlertTriangle, CheckCircle2, HardDrive, LogIn, Pencil, Plus, ShieldAlert, Star, Trash2,
} from 'lucide-vue-next'
import { invoke } from '@/lib/tauri'
import { Banner, Button, Card, InfoTip, Input, Spinner } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useGoogleAccountsStore } from '@/stores/googleAccounts'
import type { GoogleAccount } from '@/stores/googleCalendar'
import { enterUnlessIme } from '@/lib/imeKey'
import { googleRowLocked, googleSignInErrorText, isGoogleOauthCancelled } from '@/lib/googleOauth'
import GoogleOauthPanel from './GoogleOauthPanel.vue'
import { useGoogleOauth } from './useGoogleOauth'

const { t } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()

const props = defineProps<{ accountId?: string | null }>()
const emit = defineEmits<{ added: [id: string] }>()

const googleStore = useGoogleAccountsStore()
const shown = computed(() => (props.accountId ? googleStore.accounts.filter((a) => a.id === props.accountId) : []))
const googleHasClient = ref(false)
const googleClientId = ref('')
const googleClientSecret = ref('')
const googleNewLabel = ref('')
const googleAdding = ref(false)
const googleError = ref<string | null>(null)
// Reveal the credential form even when creds are already saved (to change them).
const showGoogleClientForm = ref(false)
const googleEditing = ref<string | null>(null)
const googleEditLabel = ref('')
// The waiting sign-ins (add, row re-auth), for "Sign in from another machine".
const addOauth = useGoogleOauth()
const reauthOauth = useGoogleOauth()

async function loadGoogleStatus() {
  try {
    await googleStore.fetch()
    googleHasClient.value = (await invoke<{ has_client: boolean }>('google_client_status')).has_client
  } catch { /* leave defaults */ }
}
async function addGoogleAccount() {
  googleError.value = null
  const label = googleNewLabel.value.trim()
  if (!label) { googleError.value = t('cloudAccounts.google.enterLabel'); return }
  const needCreds = !googleHasClient.value || showGoogleClientForm.value
  if (needCreds && (!googleClientId.value.trim() || !googleClientSecret.value.trim())) {
    googleError.value = t('cloudAccounts.google.enterBothCreds')
    return
  }
  googleAdding.value = true
  const attempt = addOauth.newAttempt()
  try {
    const account = await invoke<GoogleAccount>('add_google_account', {
      label,
      attempt,
      ...(needCreds ? { clientId: googleClientId.value.trim(), clientSecret: googleClientSecret.value.trim() } : {}),
    })
    googleNewLabel.value = ''
    googleClientSecret.value = ''
    showGoogleClientForm.value = false
    await loadGoogleStatus()
    toast.success(t('cloudAccounts.google.accountAdded'))
    emit('added', account.id)
  } catch (e) {
    if (!isGoogleOauthCancelled(e)) googleError.value = googleSignInErrorText(e, (k, p) => t(k, p))
  } finally {
    addOauth.end(attempt)
    googleAdding.value = false
  }
}
async function removeGoogleAccount(acc: GoogleAccount) {
  if (!(await confirm({ title: t('cloudAccounts.google.removeTitle', { label: acc.label }), message: t('cloudAccounts.google.removeMessage') }))) return
  googleAccountError.value[acc.id] = ''
  try {
    await invoke('delete_google_account', { id: acc.id })
    await loadGoogleStatus()
    toast.success(t('cloudAccounts.google.accountRemoved'))
  } catch (e) { googleAccountError.value[acc.id] = backendErrorText(e, t) }
}
async function saveGoogleRename(acc: GoogleAccount) {
  const label = googleEditLabel.value.trim()
  googleAccountError.value[acc.id] = ''
  if (!label || label === acc.label) { googleEditing.value = null; return }
  try {
    await invoke('rename_google_account', { id: acc.id, label })
    googleEditing.value = null
    await loadGoogleStatus()
  } catch (e) { googleAccountError.value[acc.id] = backendErrorText(e, t) }
}
async function makeGoogleDefault(acc: GoogleAccount) {
  googleAccountError.value[acc.id] = ''
  try {
    await invoke('set_default_google_account', { id: acc.id })
    await loadGoogleStatus()
  } catch (e) { googleAccountError.value[acc.id] = backendErrorText(e, t) }
}
async function forgetGoogleClient() {
  if (!(await confirm({ title: t('cloudAccounts.google.forgetTitle'), message: t('cloudAccounts.google.forgetMessage') }))) return
  try {
    await invoke('google_forget_client')
    googleClientId.value = ''
    googleClientSecret.value = ''
    showGoogleClientForm.value = false
    await loadGoogleStatus()
    toast.success(t('cloudAccounts.google.credsRemoved'))
  } catch (e) { googleError.value = backendErrorText(e, t) }
}

// --- Google validate / re-login (mirrors the AWS section) ---
interface GoogleValidation { email: string; scope: string; missing_scopes: string[] }
// Short, human-readable label for a Google scope URL (last path segment).
function scopeLabel(scope: string): string {
  return scope.split('/').pop() || scope
}
const GOOGLE_LOGIN_REQUIRED = 'GOOGLE_LOGIN_REQUIRED'
const googleValidations = ref<Record<string, GoogleValidation>>({})
const googleAccountError = ref<Record<string, string>>({})
const googleLoginNeeded = ref<Record<string, boolean>>({})
const googleBusyAccount = ref<string | null>(null)

async function handleValidateGoogle(id: string) {
  googleBusyAccount.value = id
  googleAccountError.value[id] = ''
  googleLoginNeeded.value[id] = false
  delete googleValidations.value[id]
  try {
    googleValidations.value[id] = await invoke<GoogleValidation>('validate_google_account', { id })
    await loadGoogleStatus()
  } catch (e) {
    // "Needs login" is a state (amber notice), not a hard error (red).
    if (String(e).includes(GOOGLE_LOGIN_REQUIRED)) {
      googleLoginNeeded.value[id] = true
    } else {
      googleAccountError.value[id] = googleSignInErrorText(e, (k, p) => t(k, p))
    }
  } finally {
    // Another row's sign-in may have taken the busy slot meanwhile; leave it.
    if (googleBusyAccount.value === id) googleBusyAccount.value = null
  }
}

async function handleGoogleReauth(id: string) {
  googleBusyAccount.value = id
  googleAccountError.value[id] = ''
  const attempt = reauthOauth.newAttempt()
  try {
    await invoke<GoogleAccount>('reauth_google_account', { id, attempt })
    reauthOauth.end(attempt)
    googleLoginNeeded.value[id] = false
    await loadGoogleStatus()
    // Re-validate straight away so a successful login turns the row green.
    await handleValidateGoogle(id)
  } catch (e) {
    if (!isGoogleOauthCancelled(e)) googleAccountError.value[id] = googleSignInErrorText(e, (k, p) => t(k, p))
  } finally {
    reauthOauth.end(attempt)
    if (googleBusyAccount.value === id) googleBusyAccount.value = null
  }
}

onMounted(loadGoogleStatus)
</script>

<template>
  <Card body-class="p-4 space-y-4">
    <template #header>
      <HardDrive class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('cloudAccounts.google.title') }}</span>
      <InfoTip v-if="!accountId" :text="t('cloudAccounts.google.intro')" />
    </template>

    <template v-if="!accountId">
      <Banner :icon="ShieldAlert" class="leading-relaxed">
        <span class="text-muted-foreground">
          {{ t('cloudAccounts.google.credsWarning') }}
        </span>
      </Banner>
    </template>

    <!-- Connected accounts list -->
    <div v-if="shown.length" class="space-y-2">
      <div
        v-for="acc in shown"
        :key="acc.id"
        class="border border-border rounded-md p-3 space-y-2"
      >
        <template v-if="googleEditing !== acc.id">
          <div class="flex items-center justify-between gap-2">
            <div class="min-w-0">
              <div class="text-sm font-medium flex items-center gap-1.5">
                <CheckCircle2 class="h-3.5 w-3.5 shrink-0 text-success" />
                <span class="min-w-0 truncate">{{ acc.label }}</span>
                <span v-if="acc.is_default" class="shrink-0 text-2xs font-medium text-primary border border-primary/40 rounded px-1">{{ t('cloudAccounts.google.default') }}</span>
              </div>
              <div class="text-2xs text-muted-foreground truncate">{{ acc.email || t('cloudAccounts.google.driveGmail') }}</div>
            </div>
            <div class="flex items-center gap-1 shrink-0">
              <Button
                variant="outline"
                size="xs"
                :disabled="googleRowLocked(googleBusyAccount, acc.id, !!reauthOauth.state.attempt)"
                @click="handleValidateGoogle(acc.id)"
              >
                {{ googleBusyAccount === acc.id ? '…' : t('cloudAccounts.google.validate') }}
              </Button>
              <Button
                v-if="googleLoginNeeded[acc.id] || googleValidations[acc.id]?.missing_scopes?.length"
                variant="outline"
                size="xs"
                :disabled="googleRowLocked(googleBusyAccount, acc.id, !!reauthOauth.state.attempt)"
                @click="handleGoogleReauth(acc.id)"
              >
                <LogIn class="h-3 w-3" />
                {{ t('cloudAccounts.google.login') }}
              </Button>
              <Button v-if="!acc.is_default" size="icon-sm" variant="ghost" :title="t('cloudAccounts.google.setAsDefault')" :aria-label="t('cloudAccounts.google.setAsDefault')" @click="makeGoogleDefault(acc)">
                <Star class="h-3.5 w-3.5" />
              </Button>
              <Button size="icon-sm" variant="ghost" :title="t('cloudAccounts.google.rename')" :aria-label="t('cloudAccounts.google.rename')" @click="googleEditing = acc.id; googleEditLabel = acc.label">
                <Pencil class="h-3.5 w-3.5" />
              </Button>
              <Button size="icon-sm" variant="destructive-ghost" :title="t('common.remove')" :aria-label="t('common.remove')" @click="removeGoogleAccount(acc)">
                <Trash2 class="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
          <Banner
            v-if="googleValidations[acc.id] && !googleValidations[acc.id].missing_scopes?.length"
            tone="success"
          >
            <div class="font-medium text-success">{{ t('cloudAccounts.google.valid') }}</div>
            <p v-if="googleValidations[acc.id].email" class="text-muted-foreground mt-1 truncate">
              {{ googleValidations[acc.id].email }}
            </p>
          </Banner>
          <Banner
            v-else-if="googleValidations[acc.id]?.missing_scopes?.length"
            tone="warning"
          >
            <span>{{ t('cloudAccounts.google.missingScopes', { scopes: googleValidations[acc.id].missing_scopes.map(scopeLabel).join(', ') }) }}</span>
          </Banner>
          <Banner
            v-if="googleLoginNeeded[acc.id]"
            tone="warning"
          >
            <span>{{ googleBusyAccount === acc.id ? t('cloudAccounts.google.loggingIn') : t('cloudAccounts.google.loginExpired') }}</span>
          </Banner>
          <GoogleOauthPanel v-if="googleBusyAccount === acc.id && reauthOauth.state.attempt" :oauth="reauthOauth" />
        </template>
        <template v-else>
          <div class="flex items-center gap-2">
            <Input v-model="googleEditLabel" size="sm" class="flex-1" @keydown.enter="enterUnlessIme($event, () => saveGoogleRename(acc))" />
            <Button size="sm" @click="saveGoogleRename(acc)">{{ t('common.save') }}</Button>
            <Button size="sm" variant="ghost" @click="googleEditing = null; googleAccountError[acc.id] = ''">{{ t('common.cancel') }}</Button>
          </div>
        </template>
        <p v-if="googleAccountError[acc.id]" class="text-2xs text-destructive">{{ googleAccountError[acc.id] }}</p>
      </div>
    </div>

    <!-- Add account -->
    <div v-if="!accountId" class="border border-border/60 rounded-md p-3 space-y-2.5">
      <div class="text-2xs font-medium text-muted-foreground uppercase tracking-wider">
        {{ googleStore.accounts.length ? t('cloudAccounts.google.addAnother') : t('cloudAccounts.google.connectAccount') }}
      </div>

      <div v-if="googleHasClient && !showGoogleClientForm" class="text-2xs text-muted-foreground flex items-center gap-1.5">
        <CheckCircle2 class="h-3.5 w-3.5 text-success" />
        {{ t('cloudAccounts.google.credsSaved') }}
      </div>

      <!-- Credential form (first time, or when changing creds) -->
      <template v-if="!googleHasClient || showGoogleClientForm">
        <div class="space-y-1.5">
          <label class="text-2xs font-medium text-muted-foreground uppercase tracking-wider">{{ t('cloudAccounts.google.clientId') }}</label>
          <Input v-model="googleClientId" size="sm" placeholder="xxxxx.apps.googleusercontent.com" />
        </div>
        <div class="space-y-1.5">
          <label class="text-2xs font-medium text-muted-foreground uppercase tracking-wider">{{ t('cloudAccounts.google.clientSecret') }}</label>
          <Input v-model="googleClientSecret" type="password" size="sm" placeholder="GOCSPX-…" />
        </div>
      </template>

      <div class="space-y-1.5">
        <label class="text-2xs font-medium text-muted-foreground uppercase tracking-wider">{{ t('cloudAccounts.google.accountLabel') }}</label>
        <Input v-model="googleNewLabel" size="sm" :placeholder="t('cloudAccounts.google.labelPlaceholder')" @keydown.enter="enterUnlessIme($event, addGoogleAccount)" />
      </div>

      <div v-if="googleError" class="text-2xs text-destructive flex items-start gap-1.5">
        <AlertTriangle class="h-3.5 w-3.5 shrink-0 mt-0.5" />
        <span>{{ googleError }}</span>
      </div>

      <div class="flex items-center gap-2 flex-wrap">
        <Button size="sm" :disabled="googleAdding" @click="addGoogleAccount">
          <Spinner v-if="googleAdding" size="sm" />
          <Plus v-else class="h-3.5 w-3.5" />
          {{ googleAdding ? t('cloudAccounts.google.waitingForGoogle') : t('cloudAccounts.google.addAccount') }}
        </Button>
        <Button v-if="googleHasClient && !showGoogleClientForm" size="sm" variant="ghost" :disabled="googleAdding" @click="showGoogleClientForm = true">
          <Pencil class="h-3.5 w-3.5" /> {{ t('cloudAccounts.google.changeCredentials') }}
        </Button>
        <Button v-if="googleHasClient && showGoogleClientForm" size="sm" variant="ghost" :disabled="googleAdding" @click="showGoogleClientForm = false">
          {{ t('common.cancel') }}
        </Button>
        <Button v-if="googleHasClient" size="sm" variant="ghost" :disabled="googleAdding" @click="forgetGoogleClient">
          <Trash2 class="h-3.5 w-3.5" /> {{ t('cloudAccounts.google.forgetSaved') }}
        </Button>
      </div>
      <GoogleOauthPanel v-if="googleAdding" :oauth="addOauth" />
    </div>

    <div v-if="!accountId" class="rounded-md border border-border/60 bg-muted/30 p-3 space-y-2">
      <div class="text-2xs font-medium text-muted-foreground uppercase tracking-wider">{{ t('cloudAccounts.google.availableTools') }}</div>
      <div class="grid grid-cols-2 gap-x-4 gap-y-1 text-2xs text-muted-foreground">
        <span>📁 drive_list / search / read / download</span>
        <span>✏️ drive_create / upload / update / rename / move</span>
        <span>🗑️ drive_delete (permanent) · share / permissions</span>
        <span>📊 sheets_info / read / update / append</span>
        <span>📧 mail_list_messages / search / read_message / read_thread</span>
        <span>📎 mail_list_attachments / download_attachment(s)</span>
        <span>✉️ mail_send / create_draft / reply</span>
        <span>🏷️ mail_modify_labels / mark / trash / delete</span>
        <span>📅 cal_list_calendars / list_events / search_events</span>
        <span>🕒 cal_freebusy / get_event / respond_event</span>
        <span>🗓️ cal_create_event / update_event / delete_event</span>
      </div>
    </div>
  </Card>
</template>
