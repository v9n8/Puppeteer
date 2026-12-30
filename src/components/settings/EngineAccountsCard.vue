<script setup lang="ts">
// Settings → "Engines & accounts" → Accounts (UX-42): one list of the Claude
// (CLAUDE_CONFIG_DIR) and Codex (CODEX_HOME) accounts, a badge for the kind on
// each row (lib/engineAccounts), and one "Add account" button for both. The
// Claude and Codex auto-balancers stay below the list (lib/autoBalance).
// SettingsView fetches both account stores before showing the sections.
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { backendErrorText } from '@/lib/backendError'
import { ArrowRightLeft, LogIn, Pencil, Plus, Star, Trash2, UserCircle } from 'lucide-vue-next'
import { Badge, Banner, Button, Card, InfoTip, Input, Spinner, ToggleSwitch } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { useBudgetStore } from '@/stores/budget'
import { useSettingsForm } from './useSettingsForm'
import SettingsRow from './SettingsRow.vue'
import AccountLoginProgress from './AccountLoginProgress.vue'
import AddAccountDialog from './AddAccountDialog.vue'
import RenameAccountModal from './RenameAccountModal.vue'
import { accountRows, usagePeriodKey, type AccountKind, type AccountRow } from '@/lib/engineAccounts'
import { deleteWithImpact } from '@/lib/accountDelete'
import { isImpactChanged } from '@/lib/impactPlan'
import { balanceSuggestion, isAutoBalanceOn, showsAutoBalance } from '@/lib/autoBalance'
import { useAccountLogin } from './useAccountLogin'

const { t } = useI18n()
const { confirm } = useConfirm()
const { confirmImpact } = useImpactConfirm()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const budget = useBudgetStore()
const { settings, loading } = useSettingsForm()
const claudeStore = useClaudeAccountsStore()
const codexStore = useCodexAccountsStore()
const login = useAccountLogin()

const addOpen = ref(false)

const rows = computed(() => accountRows({
  claude: claudeStore.accounts,
  claudeBudgets: claudeStore.budgets,
  codex: codexStore.accounts,
  codexBudgets: codexStore.budgets,
}))

// The account whose label the rename dialog edits (V3-60).
const renaming = ref<AccountRow | null>(null)
const renameBusy = ref(false)
const renameError = ref<string | null>(null)
const busy = ref<string | null>(null)
const errors = ref<Record<string, string>>({})
// Last validation result per account, shown inline instead of via a toast.
const validations = ref<Record<string, { logged_in: boolean; email: string | null }>>({})

function statusTone(status: string | null): string {
  switch (status) {
    case 'ready': return 'text-success'
    case 'needs_login': return 'text-warning'
    case 'error': return 'text-destructive'
    default: return 'text-muted-foreground'
  }
}

function storeOf(kind: AccountKind) {
  return kind === 'claude' ? claudeStore : codexStore
}

function startEdit(row: AccountRow) {
  renameError.value = null
  renaming.value = row
}

async function saveEdit(row: AccountRow, label: string) {
  renameBusy.value = true
  renameError.value = null
  try {
    await storeOf(row.kind).rename(row.id, label)
    renaming.value = null
    toast.success(t('settings.github.accountUpdated'))
  } catch (e) {
    renameError.value = backendErrorText(e, t)
  } finally {
    renameBusy.value = false
  }
}

function signIn(row: AccountRow) {
  errors.value[row.key] = ''
  delete validations.value[row.key]
  void login.start(row.kind, row.id)
}

async function validate(row: AccountRow) {
  busy.value = row.key
  errors.value[row.key] = ''
  delete validations.value[row.key]
  login.clear(row.kind, row.id)
  try {
    validations.value[row.key] = await storeOf(row.kind).validate(row.id)
  } catch (e) {
    errors.value[row.key] = backendErrorText(e, t)
  } finally {
    busy.value = null
  }
}

async function setDefault(row: AccountRow) {
  try {
    if (row.kind === 'claude') {
      await claudeStore.setDefault(row.id)
      // The desktop badge follows the default account — refresh it now.
      budget.refresh()
    } else {
      await codexStore.setDefault(row.id)
    }
  } catch (e) {
    toastError(e, { summary: t('settings.accounts.setDefaultFailed') })
  }
}

// Pinned projects / sessions or the default first show what the delete
// changes (lib/accountDelete); an account nothing depends on keeps the plain confirm.
async function remove(row: AccountRow) {
  const claude = row.kind === 'claude'
  const store = storeOf(row.kind)
  const apply = async (fingerprint: string | null) => {
    await login.stop(row.kind, row.id)
    await store.remove(row.id, fingerprint)
    login.clear(row.kind, row.id)
  }
  try {
    const outcome = await deleteWithImpact({
      confirmImpact,
      preview: () => store.previewRemove(row.id),
      apply: async (fingerprint) => {
        try {
          await apply(fingerprint)
        } catch (e) {
          // The dialog previews again on impact_changed; anything else it toasts as given.
          throw isImpactChanged(e) ? e : new Error(backendErrorText(e, t))
        }
      },
      confirmPlain: () => confirm({
        title: claude ? t('settings.claude.deleteTitle') : t('settings.accounts.deleteCodexTitle'),
        message: claude ? t('settings.claude.deleteMessage') : t('settings.accounts.deleteCodexMessage'),
        confirmLabel: t('common.delete'),
      }),
      opLabel: t('accountImpact.op'),
    })
    if (outcome === 'deleted') toast.success(t('settings.github.accountDeleted'))
  } catch (e) {
    toastError(e, { summary: t('settings.accounts.deleteFailed') })
  }
}

// --- Claude auto-balance --------------------------------------------------

const balanceOn = computed(() => isAutoBalanceOn(settings.value.claude_auto_balance))
// Label of the account the balancer suggests as default; null = no worthwhile swap.
const balanceSuggested = computed(() => balanceSuggestion(claudeStore.balance, claudeStore.accounts))

async function applyBalanceSuggestion() {
  const id = claudeStore.balance?.recommended_id
  if (!id) return
  try {
    await claudeStore.setDefault(id)
    budget.refresh()
  } catch (e) {
    toastError(e, { summary: t('settings.accounts.setDefaultFailed') })
  }
}

// Re-read the balance verdict shortly after the balance settings change (the
// backend reads them from the DB, so wait out the debounced persist).
watch(
  () => [
    settings.value.claude_auto_balance,
    settings.value.claude_auto_balance_swap_threshold_pct,
    settings.value.claude_auto_balance_min_swap_minutes,
  ],
  () => {
    if (loading.value) return
    setTimeout(() => claudeStore.fetchBalance(), 700)
  },
)

// --- Codex auto-balance (AU-25), the same block on the Codex keys ---------

const codexBalanceOn = computed(() => isAutoBalanceOn(settings.value.codex_auto_balance))
const codexBalanceSuggested = computed(() => balanceSuggestion(codexStore.balance, codexStore.accounts))

async function applyCodexBalanceSuggestion() {
  const id = codexStore.balance?.recommended_id
  if (!id) return
  try {
    await codexStore.setDefault(id)
  } catch (e) {
    toastError(e, { summary: t('settings.accounts.setDefaultFailed') })
  }
}

watch(
  () => [
    settings.value.codex_auto_balance,
    settings.value.codex_auto_balance_swap_threshold_pct,
    settings.value.codex_auto_balance_min_swap_minutes,
  ],
  () => {
    if (loading.value) return
    setTimeout(() => codexStore.fetchBalance(), 700)
  },
)

onMounted(() => {
  // The shared ~/.codex login's usage (a stored snapshot, no engine call).
  void budget.refreshCodex()
})
</script>

<template>
  <Card body-class="p-4 space-y-4">
    <template #header>
      <UserCircle class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('settings.engines.accounts') }}</span>
      <InfoTip :text="t('settings.accounts.intro')" />
      <Button size="xs" class="ml-auto" @click="addOpen = true">
        <Plus class="h-3 w-3" />
        {{ t('settings.claude.addAccount') }}
      </Button>
    </template>

    <!-- Kept on screen as one line: where the credential lives matters before adding one. -->
    <div class="flex items-center gap-1.5 text-2xs text-muted-foreground">
      <span>{{ t('settings.accounts.securityShort') }}</span>
      <InfoTip :text="t('settings.accounts.securityNote')" />
    </div>

    <!-- Account list: Claude, then Codex -->
    <div v-if="rows.length" class="space-y-2">
      <div
        v-for="row in rows"
        :key="row.key"
        class="border border-border rounded-md p-3 space-y-2"
      >
        <div class="flex items-center justify-between gap-2">
          <div class="min-w-0">
            <div class="flex items-center gap-1.5 min-w-0">
              <Badge size="xs" :tone="row.kind === 'claude' ? 'primary' : 'info'">
                {{ row.kind === 'claude' ? t('settings.accounts.typeClaude') : t('settings.accounts.typeCodex') }}
              </Badge>
              <span class="text-sm font-medium truncate" :title="row.label">{{ row.label }}</span>
              <span
                v-if="row.isDefault"
                class="inline-flex shrink-0 items-center gap-0.5 text-2xs text-primary font-medium"
              >
                <Star class="h-2.5 w-2.5" fill="currentColor" />
                {{ t('settings.claude.default') }}
              </span>
            </div>
            <div class="text-2xs truncate" :class="statusTone(row.status)">
              <template v-if="row.status">{{ t(`settings.claude.status.${row.status}`) }}</template>
              <span v-if="login.running(row.kind, row.id)" class="text-muted-foreground"> · {{ t('settings.claude.waitingLogin') }}</span>
              <span v-if="row.detail" class="text-muted-foreground" :title="row.detail">{{ row.status ? ' · ' : '' }}{{ row.detail }}</span>
              <span
                v-if="row.usage"
                class="text-muted-foreground"
                :class="{ 'text-warning': row.usage.warning, 'text-destructive': row.usage.over }"
              >
                · {{ t('settings.claude.usagePercent', {
                  percent: row.usage.percent,
                  period: t(`settings.claude.period.${usagePeriodKey(row.usage)}`),
                }) }}
              </span>
            </div>
          </div>
          <div class="flex items-center gap-1 shrink-0">
            <Button
              variant="outline"
              size="xs"
              :disabled="busy === row.key"
              @click="validate(row)"
            >
              <Spinner v-if="busy === row.key" size="xs" />
              {{ t('settings.claude.validate') }}
            </Button>
            <Button
              v-if="login.running(row.kind, row.id)"
              variant="outline"
              size="xs"
              @click="login.cancel(row.kind, row.id)"
            >
              {{ t('common.cancel') }}
            </Button>
            <Button
              v-else-if="row.status !== 'ready'"
              variant="outline"
              size="xs"
              @click="signIn(row)"
            >
              <LogIn class="h-3 w-3" />
              {{ t('settings.claude.login') }}
            </Button>
            <Button
              v-else
              variant="ghost"
              size="icon-sm"
              :title="t('settings.accounts.signInAgain')"
              :aria-label="t('settings.accounts.signInAgain')"
              @click="signIn(row)"
            >
              <LogIn class="h-3.5 w-3.5" />
            </Button>
            <Button
              v-if="!row.isDefault"
              variant="ghost"
              size="icon-sm"
              :title="t('settings.claude.setDefault')"
              :aria-label="t('settings.claude.setDefault')"
              @click="setDefault(row)"
            >
              <Star class="h-3.5 w-3.5" />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              :title="t('common.edit')"
              :aria-label="t('common.edit')"
              @click="startEdit(row)"
            >
              <Pencil class="h-3.5 w-3.5" />
            </Button>
            <Button
              variant="destructive-ghost"
              size="icon-sm"
              :title="t('common.delete')"
              :aria-label="t('common.delete')"
              @click="remove(row)"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>

        <AccountLoginProgress
          v-if="login.runs[row.key] && login.runs[row.key].state !== 'cancelled'"
          :kind="row.kind"
          :run="login.runs[row.key]"
          @submit-code="login.submitCode(row.id, $event)"
          @use-device-code="login.start(row.kind, row.id, true)"
          @retry="login.start(row.kind, row.id, login.runs[row.key].deviceAuth)"
        />
        <Banner v-else-if="validations[row.key]?.logged_in" tone="success">
          <div class="font-medium text-success">{{ t('settings.claude.validReady') }}</div>
          <p v-if="validations[row.key].email" class="text-muted-foreground mt-1 truncate" :title="validations[row.key].email ?? ''">
            {{ validations[row.key].email }}
          </p>
        </Banner>
        <Banner v-else-if="validations[row.key]" tone="warning">
          <span>{{ t('settings.claude.validNeedsLogin') }}</span>
        </Banner>

        <Banner v-if="errors[row.key]" tone="destructive" live>
          {{ errors[row.key] }}
          <template #actions>
            <Button variant="outline" size="xs" @click="validate(row)">{{ t('common.retry') }}</Button>
          </template>
        </Banner>
      </div>
    </div>

    <!-- Auto-balance the Claude default across accounts -->
    <div v-if="showsAutoBalance(claudeStore.accounts.length)" class="space-y-3">
      <SettingsRow :label="t('settings.claude.balance.title')" :hint="t('settings.claude.balance.hint')">
        <div class="flex min-[901px]:justify-end">
          <ToggleSwitch
            size="md"
            :checked="balanceOn"
            :label="t('settings.claude.balance.title')"
            @toggle="settings.claude_auto_balance = balanceOn ? 'false' : 'true'"
          />
        </div>
      </SettingsRow>

      <!-- Always shown, locked while the switch is off: the values stay for when it is back on. -->
      <div class="space-y-3 pl-4">
        <SettingsRow :label="t('settings.claude.balance.cooldown')">
          <Input
            v-model="settings.claude_auto_balance_min_swap_minutes"
            type="number" min="0" max="1440" placeholder="10"
            :disabled="!balanceOn"
            :class="{ 'bg-muted/60 text-muted-foreground cursor-not-allowed': !balanceOn }"
          />
        </SettingsRow>
        <SettingsRow :label="t('settings.claude.balance.threshold')">
          <Input
            v-model="settings.claude_auto_balance_swap_threshold_pct"
            type="number" min="0" max="100" placeholder="10"
            :disabled="!balanceOn"
            :class="{ 'bg-muted/60 text-muted-foreground cursor-not-allowed': !balanceOn }"
          />
        </SettingsRow>
      </div>

      <Banner v-if="balanceSuggested !== null" tone="info" :icon="ArrowRightLeft">
        {{ t('settings.claude.balance.suggest', { account: balanceSuggested }) }}
        <template v-if="settings.claude_auto_balance === 'false'" #actions>
          <Button size="xs" variant="outline" @click="applyBalanceSuggestion">
            {{ t('settings.claude.setDefault') }}
          </Button>
        </template>
      </Banner>
    </div>

    <!-- Auto-balance the Codex default across its managed accounts -->
    <div v-if="showsAutoBalance(codexStore.accounts.length)" class="space-y-3">
      <SettingsRow :label="t('settings.accounts.codexBalanceTitle')" :hint="t('settings.accounts.codexBalanceHint')">
        <div class="flex min-[901px]:justify-end">
          <ToggleSwitch
            size="md"
            :checked="codexBalanceOn"
            :label="t('settings.accounts.codexBalanceTitle')"
            @toggle="settings.codex_auto_balance = codexBalanceOn ? 'false' : 'true'"
          />
        </div>
      </SettingsRow>

      <div class="space-y-3 pl-4">
        <SettingsRow :label="t('settings.claude.balance.cooldown')">
          <Input
            v-model="settings.codex_auto_balance_min_swap_minutes"
            type="number" min="0" max="1440" placeholder="10"
            :disabled="!codexBalanceOn"
            :class="{ 'bg-muted/60 text-muted-foreground cursor-not-allowed': !codexBalanceOn }"
          />
        </SettingsRow>
        <SettingsRow :label="t('settings.claude.balance.threshold')">
          <Input
            v-model="settings.codex_auto_balance_swap_threshold_pct"
            type="number" min="0" max="100" placeholder="10"
            :disabled="!codexBalanceOn"
            :class="{ 'bg-muted/60 text-muted-foreground cursor-not-allowed': !codexBalanceOn }"
          />
        </SettingsRow>
      </div>

      <Banner v-if="codexBalanceSuggested !== null" tone="info" :icon="ArrowRightLeft">
        {{ t('settings.claude.balance.suggest', { account: codexBalanceSuggested }) }}
        <template v-if="settings.codex_auto_balance === 'false'" #actions>
          <Button size="xs" variant="outline" @click="applyCodexBalanceSuggestion">
            {{ t('settings.claude.setDefault') }}
          </Button>
        </template>
      </Banner>
    </div>
  </Card>

  <AddAccountDialog v-model:open="addOpen" :login="login" />
  <RenameAccountModal
    :open="!!renaming"
    :label="renaming?.label ?? ''"
    :busy="renameBusy"
    :error="renameError"
    @update:open="(open) => { if (!open) renaming = null }"
    @save="(label) => renaming && saveEdit(renaming, label)"
  />
</template>
