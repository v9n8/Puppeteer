<script setup lang="ts">
// "Display" button + popover of the Mentions screen: the muted threads and
// repos, each with Unmute. Same trigger and panel as the PR Inbox's Display
// popover (PrInboxDisplayPopover), so view settings look alike.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import type { MuteEntry } from '@/lib/githubMentions'
import { Badge, Button, DropdownLabel } from '@/components/ui'
import { SlidersHorizontal } from 'lucide-vue-next'

defineProps<{ muted: readonly MuteEntry[] }>()
const emit = defineEmits<{ unmute: [key: string] }>()

const { t } = useI18n()
const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => { open.value = false })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)
</script>

<template>
  <div ref="wrap" class="relative shrink-0">
    <Button
      variant="outline"
      :class="open ? 'bg-accent text-foreground' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :title="t('prInbox.display.button')"
      :aria-label="t('prInbox.display.button')"
      @click="open = !open"
    >
      <SlidersHorizontal class="h-3.5 w-3.5" />
      <span>{{ t('prInbox.display.button') }}</span>
    </Button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('prInbox.display.button')"
      class="absolute right-0 top-full z-50 mt-2 max-h-[70vh] w-72 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border border-popover-border bg-popover p-3 shadow-xl shadow-black/30"
    >
      <DropdownLabel class="mb-1.5">{{ t('githubMentions.mutedTitle') }}</DropdownLabel>
      <p v-if="muted.length === 0" class="px-1.5 py-1 text-xs text-muted-foreground">{{ t('githubMentions.mutedEmpty') }}</p>
      <ul v-else class="flex flex-col gap-0.5">
        <li v-for="m in muted" :key="m.key" class="flex min-w-0 items-center gap-2 rounded-md px-1.5 py-1 text-xs hover:bg-accent/60">
          <Badge tone="neutral" size="xs" class="shrink-0">{{ t(`githubMentions.mutedScope.${m.scope}`) }}</Badge>
          <span class="min-w-0 flex-1 truncate" :title="m.label || m.key">{{ m.label || m.key }}</span>
          <Button variant="ghost" size="xs" class="shrink-0" @click="emit('unmute', m.key)">{{ t('githubMentions.unmute') }}</Button>
        </li>
      </ul>
    </div>
  </div>
</template>
