<script setup lang="ts">
// The active side chat tab's title line (SE-60): click it, or "Rename" in the
// ⋯ menu, to name the side chat in place (✓ / Enter saves, ✕ / Esc cancels),
// as SessionTitle does for a session. A blank name clears it: the tab is titled
// from its first prompt again. A tab with no side chat yet (opening, failed,
// waiting for its fork) only reads its title.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, X } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { attachFileLabels } from '@/i18n/attachFileLabels'
import { backendErrorText } from '@/lib/backendError'
import { returnFocusFrom } from '@/lib/dialogFocus'
import { escUnlessIme } from '@/lib/imeKey'
import { sideChatAutoTitle, sideChatNameDraft, sideChatRenameChanges, type SideChatTab } from '@/lib/sideChat'
import { useSideChatsStore } from '@/stores/sideChats'
import { useRunSession } from './useRunSession'

const props = defineProps<{ tab: SideChatTab; label: string }>()
const { t } = useI18n()
const { toast } = useToast()
const store = useSideChatsStore()
const { currentRunId } = useRunSession()

const canRename = computed(() => !!props.tab.side)
// An empty field shows what saving it leaves on the tab: the automatic title, not the name.
const placeholder = computed(() => sideChatAutoTitle(props.tab, attachFileLabels()) ?? t('run.sideChat.untitled'))
const editing = ref(false)
const draft = ref('')
const inputEl = ref<HTMLInputElement | null>(null)
const nameBtn = ref<HTMLButtonElement | null>(null)

function start() {
  if (!canRename.value) return
  draft.value = sideChatNameDraft(props.tab, attachFileLabels())
  editing.value = true
  nextTick(() => {
    inputEl.value?.focus()
    inputEl.value?.select()
  })
}
// ✓ / ✕ / Enter / Esc remove the focused control, so focus falls to <body>: put it back on the
// title line (only then — a click elsewhere keeps its own focus).
function returnFocus() {
  returnFocusFrom(null, nameBtn.value, document, { lostToBody: true })
}
function reset() {
  editing.value = false
}
function cancel() {
  reset()
  void nextTick(returnFocus)
}
// The line stays mounted when another tab, or another main session's panel, shows:
// an edit left open must not carry its draft over (nor pull focus to it).
watch([currentRunId, () => props.tab.key, () => props.tab.side?.id], reset)
async function save() {
  const mainRunId = currentRunId.value
  const side = props.tab.side
  if (!editing.value || !mainRunId || !side) return
  editing.value = false
  void nextTick(returnFocus)
  if (!sideChatRenameChanges(props.tab, draft.value, attachFileLabels())) return
  try {
    await store.rename(mainRunId, side.id, draft.value)
  } catch (e) {
    toast.error(t('run.sideChat.renameFailed'), undefined, undefined, backendErrorText(e, t))
  }
}

defineExpose({ start })
</script>

<template>
  <form v-if="editing" class="flex min-w-0 flex-1 items-center gap-1" @submit.prevent="save">
    <input
      ref="inputEl"
      v-model="draft"
      type="text"
      class="h-6 min-w-0 flex-1 rounded border border-border bg-background px-1.5 text-xs font-semibold text-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring"
      :placeholder="placeholder"
      :aria-label="t('run.rename')"
      @keydown.esc="escUnlessIme($event, cancel)"
    />
    <Button
      type="submit"
      variant="ghost"
      size="icon-xs"
      class="shrink-0"
      :title="t('run.sessionTitle.save')"
      :aria-label="t('run.sessionTitle.save')"
    >
      <Check class="h-3.5 w-3.5 text-primary" />
    </Button>
    <Button
      type="button"
      variant="ghost"
      size="icon-xs"
      class="shrink-0"
      :title="t('run.sessionTitle.cancel')"
      :aria-label="t('run.sessionTitle.cancel')"
      @click="cancel"
    >
      <X class="h-3.5 w-3.5" />
    </Button>
  </form>
  <button
    v-else-if="canRename"
    ref="nameBtn"
    type="button"
    class="min-w-0 flex-1 cursor-text truncate rounded-sm px-1 text-left text-xs font-semibold transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    :title="`${label} · ${t('run.sessionTitle.renameHint')}`"
    @click="start"
  >
    {{ label }}
  </button>
  <span v-else class="min-w-0 flex-1 truncate text-xs font-semibold" :title="label">{{ label }}</span>
</template>
