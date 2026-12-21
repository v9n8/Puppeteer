<script setup lang="ts">
// Settings → "Translation": engine, per-engine models, target language and style
// used to translate highlighted text and other content (`translate_*` keys).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Languages } from 'lucide-vue-next'
import { AppSelect, Card, InfoTip } from '@/components/ui'
import { useSettingsForm } from './useSettingsForm'
import { useModelOptions } from './useModelOptions'
import SettingsRow from './SettingsRow.vue'

const { t } = useI18n()
const { settings } = useSettingsForm()
// One translation model per engine: a session translates on its own engine, so
// both choices are kept whatever the translate engine is.
const { translateClaudeModelOptions, translateCodexModelOptions } = useModelOptions()

const TRANSLATE_TARGET_OPTIONS = [
  { value: 'vi', label: 'Tiếng Việt' },
  { value: 'en', label: 'English' },
  { value: 'ja', label: '日本語 (Japanese)' },
  { value: 'zh', label: '中文 (Chinese)' },
  { value: 'ko', label: '한국어 (Korean)' },
]
const TRANSLATE_STYLE_OPTIONS = computed(() => [
  { value: 'natural', label: t('settings.translate.styleNatural') },
  { value: 'literal', label: t('settings.translate.styleLiteral') },
  { value: 'technical', label: t('settings.translate.styleTechnical') },
  { value: 'formal', label: t('settings.translate.styleFormal') },
  { value: 'casual', label: t('settings.translate.styleCasual') },
])
</script>

<template>
  <Card body-class="p-4 space-y-4">
    <template #header>
      <Languages class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('settings.translate.title') }}</span>
      <InfoTip :text="t('settings.translate.hint')" />
    </template>

      <SettingsRow search-id="translate-engine" :label="t('settings.translate.engine')" :hint="t('settings.translate.engineHint')">
        <AppSelect
          size="sm"
          v-model="settings.translate_engine"
          :options="[
            { value: 'claude', label: 'claude' },
            { value: 'codex', label: 'codex' },
          ]"
        />
      </SettingsRow>
      <SettingsRow search-id="translate-model" :label="t('settings.translate.model')" :hint="t('settings.translate.modelHint')">
        <AppSelect size="sm" v-model="settings.translate_model" :options="translateClaudeModelOptions" />
      </SettingsRow>
      <SettingsRow search-id="translate-codexModel" :label="t('settings.translate.codexModel')" :hint="t('settings.translate.codexModelHint')">
        <AppSelect size="sm" v-model="settings.translate_codex_model" :options="translateCodexModelOptions" />
      </SettingsRow>
      <SettingsRow search-id="translate-targetLanguage" :label="t('settings.translate.targetLanguage')">
        <AppSelect size="sm" v-model="settings.translate_target_lang" :options="TRANSLATE_TARGET_OPTIONS" />
      </SettingsRow>
      <SettingsRow search-id="translate-style" :label="t('settings.translate.style')">
        <AppSelect size="sm" v-model="settings.translate_style" :options="TRANSLATE_STYLE_OPTIONS" />
      </SettingsRow>
  </Card>
</template>
