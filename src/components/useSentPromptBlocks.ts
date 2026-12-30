// The run log's reader of a sent prompt's blocks (SE-48, lib/sentPromptRefs).
// A prompt carries the attached files label of the language it was sent in,
// so the label of every loaded language is recognised (the phone controller
// loads English only).
import { computed } from 'vue'
import { attachFileLabels } from '@/i18n/attachFileLabels'
import { sentPromptBlocks, type SentPromptBlock } from '@/lib/sentPromptRefs'

export function useSentPromptBlocks(): (text: string) => SentPromptBlock[] {
  const labels = computed(attachFileLabels)
  return (text) => sentPromptBlocks(text, labels.value)
}
