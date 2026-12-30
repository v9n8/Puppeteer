<script setup lang="ts">
// Settings → Connections → GitLab: mirror of the GitHub editor, plus host + email.
// Opened from the Connections list on one account (`accountId`), or with none
// on the add form. SettingsView fetches the store before showing the sections
// (the nav badge counts it too).
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { backendErrorText } from '@/lib/backendError'
import { Gitlab, Pencil, Plus, ShieldAlert, Trash2 } from 'lucide-vue-next'
import { Banner, Button, Card, FormField, InfoTip, Input, SectionLabel, Spinner } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useGitlabAccountsStore, type GitlabPatValidation } from '@/stores/gitlabAccounts'
import { deleteWithImpact } from '@/lib/accountDelete'
import { enterUnlessIme } from '@/lib/imeKey'

const { t } = useI18n()
const { confirm } = useConfirm()
const { confirmImpact } = useImpactConfirm()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()

const props = defineProps<{ accountId?: string | null }>()
const emit = defineEmits<{ added: [id: string] }>()

const glStore = useGitlabAccountsStore()
const shown = computed(() => (props.accountId ? glStore.accounts.filter((a) => a.id === props.accountId) : []))
const glNewLabel = ref('')
const glNewPat = ref('')
const glNewHost = ref('')
const glNewEmail = ref('')
const glAdding = ref(false)
const glAddError = ref<string | null>(null)
const glEditLabel = ref<Record<string, string>>({})
const glEditPat = ref<Record<string, string>>({})
const glEditHost = ref<Record<string, string>>({})
const glEditEmail = ref<Record<string, string>>({})
const glEditing = ref<string | null>(null)
const glValidations = ref<Record<string, GitlabPatValidation>>({})
const glAccountError = ref<Record<string, string>>({})
const glBusyAccount = ref<string | null>(null)

async function handleAddGitlabAccount() {
  if (!glNewLabel.value.trim() || !glNewPat.value.trim()) return
  glAdding.value = true
  glAddError.value = null
  try {
    const account = await glStore.create(
      glNewLabel.value.trim(),
      glNewPat.value.trim(),
      glNewHost.value.trim(),
      glNewEmail.value.trim(),
    )
    glNewLabel.value = ''
    glNewPat.value = ''
    glNewHost.value = ''
    glNewEmail.value = ''
    toast.success(t('settings.github.accountAdded'))
    emit('added', account.id)
  } catch (e) {
    glAddError.value = backendErrorText(e, t)
  } finally {
    glAdding.value = false
  }
}

function startGitlabEdit(id: string, label: string, host: string | null, email: string | null) {
  glEditing.value = id
  glEditLabel.value[id] = label
  glEditPat.value[id] = ''
  glEditHost.value[id] = host ?? ''
  glEditEmail.value[id] = email ?? ''
}

async function handleSaveGitlabEdit(id: string) {
  glBusyAccount.value = id
  glAccountError.value[id] = ''
  try {
    await glStore.update(
      id,
      glEditLabel.value[id]?.trim() || '',
      glEditPat.value[id],
      glEditHost.value[id],
      glEditEmail.value[id],
    )
    glEditing.value = null
    toast.success(t('settings.github.accountUpdated'))
  } catch (e) {
    glAccountError.value[id] = backendErrorText(e, t)
  } finally {
    glBusyAccount.value = null
  }
}

async function handleValidateGitlab(id: string) {
  glBusyAccount.value = id
  glAccountError.value[id] = ''
  delete glValidations.value[id]
  try {
    glValidations.value[id] = await glStore.validate(id)
  } catch (e) {
    glAccountError.value[id] = backendErrorText(e, t)
  } finally {
    glBusyAccount.value = null
  }
}

async function handleDeleteGitlabAccount(id: string) {
  // Projects that use the account: show what changes and apply exactly that.
  try {
    const outcome = await deleteWithImpact({
      confirmImpact,
      preview: () => glStore.previewRemove(id),
      apply: (fingerprint) => glStore.remove(id, fingerprint),
      confirmPlain: () => confirm({
        title: t('settings.gitlab.deleteTitle'),
        message: t('settings.gitlab.deleteMessage'),
        confirmLabel: t('common.delete'),
      }),
      opLabel: t('settings.gitlab.deleteTitle'),
    })
    // Cancelled, or failed (the dialog already said why).
    if (outcome === 'deleted') toast.success(t('settings.github.accountDeleted'))
  } catch (e) {
    toastError(e, { summary: t('settings.accounts.deleteFailed') })
  }
}
</script>

<template>
  <Card body-class="p-4 space-y-4">
    <template #header>
      <Gitlab class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('settings.gitlab.title') }}</span>
      <InfoTip v-if="!accountId" :text="t('settings.gitlab.intro')" />
    </template>
    <template v-if="!accountId">
      <Banner :icon="ShieldAlert" class="leading-relaxed">
        <span class="inline-flex items-center gap-1.5 text-muted-foreground">
          {{ t('settings.gitlab.isolationShort') }}
          <InfoTip :text="t('settings.gitlab.isolationWarning')" />
        </span>
      </Banner>
    </template>

      <!-- Account list -->
      <div v-if="shown.length" class="space-y-2">
        <div
          v-for="acc in shown"
          :key="acc.id"
          class="border border-border rounded-md p-3 space-y-2"
        >
          <!-- View mode -->
          <template v-if="glEditing !== acc.id">
            <div class="flex items-center justify-between gap-2">
              <div class="min-w-0">
                <div class="text-sm font-medium truncate">{{ acc.label }}</div>
                <div class="text-2xs text-muted-foreground truncate">
                  <span v-if="acc.username">@{{ acc.username }}</span>
                  <span v-else>{{ t('settings.gitlab.notValidated') }}</span>
                  <span v-if="acc.host" class="ml-1">· {{ acc.host }}</span>
                  <span v-if="acc.email" class="ml-1">· {{ acc.email }}</span>
                </div>
              </div>
              <div class="flex items-center gap-1 shrink-0">
                <Button
                  variant="outline"
                  size="xs"
                  :disabled="glBusyAccount === acc.id"
                  @click="handleValidateGitlab(acc.id)"
                >
                  <Spinner v-if="glBusyAccount === acc.id" size="xs" />
                  {{ t('settings.gitlab.validate') }}
                </Button>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  :title="t('common.edit')"
                  :aria-label="t('common.edit')"
                  @click="startGitlabEdit(acc.id, acc.label, acc.host, acc.email)"
                >
                  <Pencil class="h-3.5 w-3.5" />
                </Button>
                <Button
                  variant="destructive-ghost"
                  size="icon-sm"
                  :title="t('common.delete')"
                  :aria-label="t('common.delete')"
                  @click="handleDeleteGitlabAccount(acc.id)"
                >
                  <Trash2 class="h-3.5 w-3.5" />
                </Button>
              </div>
            </div>
            <Banner
              v-if="glValidations[acc.id]"
              tone="success"
            >
              <div class="font-medium text-success">{{ t('settings.gitlab.valid') }}</div>
              <p v-if="glValidations[acc.id].username || glValidations[acc.id].email" class="text-muted-foreground mt-1 truncate">
                <template v-if="glValidations[acc.id].username">@{{ glValidations[acc.id].username }}</template>
                <template v-if="glValidations[acc.id].email"> · {{ glValidations[acc.id].email }}</template>
              </p>
            </Banner>
          </template>

          <!-- Edit mode -->
          <template v-else>
            <FormField :label="t('settings.gitlab.accountLabel')">
              <Input
                v-model="glEditLabel[acc.id]"
                size="sm"
                :placeholder="t('cloudAccounts.aws.labelPlaceholder')"
              />
            </FormField>
            <FormField :label="t('settings.gitlab.hostLabel')">
              <Input
                v-model="glEditHost[acc.id]"
                size="sm"
                placeholder="https://gitlab.com"
              />
            </FormField>
            <FormField :label="t('settings.gitlab.commitEmailLabel')">
              <Input
                v-model="glEditEmail[acc.id]"
                size="sm"
                :placeholder="t('settings.gitlab.commitEmailPlaceholder')"
              />
            </FormField>
            <FormField :label="t('settings.gitlab.tokenLabel')">
              <Input
                v-model="glEditPat[acc.id]"
                type="password"
                size="sm"
                :placeholder="t('settings.gitlab.patPlaceholder')"
                class="font-mono"
              />
            </FormField>
            <div class="flex items-center gap-2">
              <Button
                :disabled="!glEditLabel[acc.id]?.trim() || glBusyAccount === acc.id"
                @click="handleSaveGitlabEdit(acc.id)"
              >
                {{ glBusyAccount === acc.id ? t('settings.gitlab.saving') : t('common.save') }}
              </Button>
              <Button
                variant="outline"
                @click="glEditing = null"
              >
                {{ t('common.cancel') }}
              </Button>
            </div>
          </template>

          <Banner v-if="glAccountError[acc.id]" tone="destructive" live>{{ glAccountError[acc.id] }}</Banner>
        </div>
      </div>

      <!-- Add account -->
      <div v-if="!accountId" class="border-t border-border/60 pt-3 space-y-3">
        <SectionLabel as="h4">{{ t('settings.gitlab.addAccount') }}</SectionLabel>
        <FormField :label="t('settings.gitlab.accountLabel')">
          <Input
            v-model="glNewLabel"
            size="sm"
            :placeholder="t('settings.gitlab.labelPlaceholder')"
          />
        </FormField>
        <FormField :label="t('settings.gitlab.hostLabel')">
          <Input
            v-model="glNewHost"
            size="sm"
            placeholder="https://gitlab.com"
          />
        </FormField>
        <FormField :label="t('settings.gitlab.commitEmailLabel')">
          <Input
            v-model="glNewEmail"
            size="sm"
            :placeholder="t('settings.gitlab.commitEmailPlaceholder')"
          />
        </FormField>
        <FormField :label="t('settings.gitlab.tokenLabel')">
          <div class="flex gap-2">
            <Input
              v-model="glNewPat"
              type="password"
              size="sm"
              placeholder="glpat-…"
              class="flex-1 font-mono"
              @keydown.enter="enterUnlessIme($event, handleAddGitlabAccount)"
            />
            <Button
              :disabled="!glNewLabel.trim() || !glNewPat.trim() || glAdding"
              @click="handleAddGitlabAccount"
            >
              <Plus class="h-3.5 w-3.5" />
              {{ glAdding ? t('settings.gitlab.adding') : t('common.add') }}
            </Button>
          </div>
        </FormField>
        <Banner v-if="glAddError" tone="destructive" live>{{ glAddError }}</Banner>
      </div>
  </Card>
</template>
