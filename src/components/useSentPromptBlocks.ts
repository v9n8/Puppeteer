// The run log's reader of a sent prompt's blocks (SE-48, lib/sentPromptRefs).
// A prompt carries the attached files label of the language it was sent in,
// so the label of every loaded language is recognised (the phone controller
// loads English only).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { sentPromptBlocks, type SentPromptBlock } from '@/lib/sentPromptRefs'

const FILE_LABEL = 'run.attachFileLabel'

export function useSentPromptBlocks(): (text: string) => SentPromptBlock[] {
  const { t, te, availableLocales } = useI18n()
  const labels = computed(() => availableLocales.filter((l) => te(FILE_LABEL, l)).map((l) => t(FILE_LABEL, {}, { locale: l })))
  return (text) => sentPromptBlocks(text, labels.value)
}
