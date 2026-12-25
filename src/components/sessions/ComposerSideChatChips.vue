<script setup lang="ts">
// The side chat chips beside the attachment chips (SE-46): each names a side
// chat of this session the message references; its block goes into the prompt
// at send. The title opens the side chat, `X` drops the reference. Styled apart
// from the file chips: the side chat icon, a primary tint, plain text.
import { useI18n } from 'vue-i18n'
import { AlertTriangle, MessagesSquare, Quote, X } from 'lucide-vue-next'
import { InfoTip } from '@/components/ui'
import type { ComposerSideChatChip } from './useComposerSessionMention'

defineProps<{ chips: ComposerSideChatChip[] }>()
const { t } = useI18n()
</script>

<template>
  <div
    v-for="chip in chips"
    :key="chip.id"
    data-side-chat-chip
    class="group flex items-center gap-1 h-6 pl-2 pr-0.5 rounded-sm border border-primary/20 bg-primary/10 text-xs max-w-64"
  >
    <MessagesSquare class="h-3.5 w-3.5 shrink-0 text-primary" aria-hidden="true" />
    <button
      type="button"
      class="truncate cursor-pointer text-left hover:underline"
      :title="chip.title"
      :aria-label="`${t('run.sideChat.refOpen')}: ${chip.title}`"
      @click="chip.open()"
    >
      {{ chip.label }}
    </button>
    <span v-if="chip.closed" class="shrink-0 text-muted-foreground">· {{ t('run.sideChat.refClosed') }}</span>
    <span v-if="chip.warning" class="inline-flex shrink-0">
      <InfoTip :text="chip.warning">
        <template #trigger>
          <AlertTriangle class="h-3 w-3 text-warning" :aria-label="chip.warning" />
        </template>
      </InfoTip>
    </span>
    <button
      v-if="chip.attach"
      type="button"
      class="h-5 w-5 rounded-sm flex items-center justify-center text-muted-foreground hover:text-foreground hover:bg-foreground/10 cursor-pointer shrink-0"
      :title="t('run.sessionDrop.attachSummary')"
      :aria-label="t('run.sessionDrop.attachSummary')"
      @click="chip.attach()"
    >
      <Quote class="h-3 w-3" />
    </button>
    <button
      type="button"
      class="h-5 w-5 rounded-sm flex items-center justify-center text-muted-foreground hover:text-foreground hover:bg-foreground/10 cursor-pointer shrink-0"
      :title="t('run.sideChat.refRemove')"
      :aria-label="t('run.sideChat.refRemove')"
      @click="chip.remove()"
    >
      <X class="h-2.5 w-2.5" />
    </button>
  </div>
</template>
