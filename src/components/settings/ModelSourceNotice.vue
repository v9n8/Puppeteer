<script setup lang="ts">
// Settings › Model, while the engine's default account needs a sign-in: names that
// account, says whose list the page shows instead (pickSettingsSource), and offers
// the two fixes. It never switches the account by itself: runs keep using the
// default until the user signs it in again or makes another account the default.
// Setting a default needs no scan: the accounts change event reloads the catalog.
import { inject, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { LogIn } from 'lucide-vue-next'
import { Banner, Button } from '@/components/ui'
import { SETTINGS_OPEN_PLACE } from '@/composables/useOpenFeatures'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { useBudgetStore } from '@/stores/budget'
import type { ModelEngine } from '@/lib/modelDefaultsUsage'
import type { SettingsSource } from '@/lib/modelCatalog'

const props = defineProps<{
  engine: ModelEngine
  source: SettingsSource
}>()

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()
const claudeAccounts = useClaudeAccountsStore()
const codexAccounts = useCodexAccountsStore()
const budget = useBudgetStore()
// Settings has no router in its own window: SettingsView provides the way to change section.
const openPlace = inject(SETTINGS_OPEN_PLACE, null)

function openEngines() {
  if (!openPlace) {
    console.error('[ModelSourceNotice] no Settings screen to open Engines & accounts in')
    return
  }
  openPlace({ section: 'engines' }).catch((e) => console.error('[ModelSourceNotice] cannot open Engines & accounts', e))
}

const busy = ref(false)
async function setDefault() {
  const other = props.source.other
  if (!other || busy.value) return
  busy.value = true
  try {
    if (props.engine === 'claude') {
      await claudeAccounts.setDefault(other.id)
      // The desktop badge follows the default account: refresh it now.
      void budget.refresh()
    } else {
      await codexAccounts.setDefault(other.id)
    }
  } catch (e) {
    toastError(e, { summary: t('settings.accounts.setDefaultFailed') })
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Banner v-if="source.needsLogin" tone="warning">
    <p class="font-medium">{{ t('modelSettings.defaultAccount.needsLogin', { name: source.needsLogin.label }) }}</p>
    <p v-if="source.fallback && source.other" class="text-2xs text-muted-foreground">
      {{ t('modelSettings.defaultAccount.showing', { other: source.other.label, name: source.needsLogin.label }) }}
    </p>
    <template #actions>
      <Button variant="outline" size="xs" @click="openEngines">
        <LogIn class="h-3.5 w-3.5" aria-hidden="true" />{{ t('modelSettings.defaultAccount.openEngines') }}
      </Button>
      <Button v-if="source.other" size="xs" :disabled="busy" @click="setDefault">
        {{ t('modelSettings.defaultAccount.setDefault', { name: source.other.label }) }}
      </Button>
    </template>
  </Banner>
</template>
