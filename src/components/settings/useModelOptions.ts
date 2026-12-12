// Claude / Codex model choices shared by Settings → "Defaults for new sessions"
// (the default model of each engine, Claude's fallback and sub-agent models) and Settings →
// "Translation" (the translate model), so the selects offer the same list: the
// eligible models the app's active source of each engine discovered. A saved ID
// the scan did not list is not offered; the host repairs the app defaults.
import { computed, onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { useModelCatalogStore } from '@/stores/modelCatalog'
import { subagentModelChoices } from '@/lib/sessionDefaults'
import { useSettingsForm } from './useSettingsForm'

export function useModelOptions() {
  const { t } = useI18n()
  const modelCatalog = useModelCatalogStore()
  const { settings } = useSettingsForm()

  const claude = () => modelCatalog.offered('claude')
  const codex = () => modelCatalog.offered('codex')
  const off = () => ({ value: '', label: t('settings.ai.fallbackOff') })

  const claudeModelOptions = computed(claude)
  // Fallback: off, then the eligible models.
  const claudeFallbackOptions = computed(() => [off(), ...claude()])
  // Sub-agents: same as the session, then the eligible models.
  const claudeSubagentOptions = computed(() => subagentModelChoices(claude(), { value: '', label: t('settings.ai.sameAsSession') }))
  const codexModelOptions = computed(codex)
  const codexFallbackOptions = computed(() => [off(), ...codex()])
  // The translate model follows the translate engine; '' lets that engine pick.
  const translateModelOptions = computed(() => [
    { value: '', label: t('settings.ai.modelDefault') },
    ...(settings.value.translate_engine === 'codex' ? codex() : claude()),
  ])

  onMounted(() => {
    modelCatalog.ensureLoaded().catch(() => {})
  })

  return { claudeModelOptions, claudeFallbackOptions, claudeSubagentOptions, codexModelOptions, codexFallbackOptions, translateModelOptions }
}
