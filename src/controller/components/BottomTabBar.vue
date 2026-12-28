<script setup lang="ts">
/**
 * The controller's bottom navigation: Inbox · Sessions · Note · Setting.
 * Hidden while a session is open (that screen is full height). The Inbox tab
 * carries the count of prompts waiting for an answer.
 */
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { FileText, Inbox, MessageSquare, Settings2 } from 'lucide-vue-next'
import { CountPill } from '@/components/ui'

export type ControllerTab = 'inbox' | 'runs' | 'note' | 'project'

const props = defineProps<{
  tab: ControllerTab
  /** Prompts waiting across all runs (the Inbox badge). */
  inboxCount: number
  /** Tabs the Host cannot serve (an older Host has no data screens). */
  hidden?: ControllerTab[]
}>()

const emit = defineEmits<{ 'update:tab': [tab: ControllerTab] }>()

const { t } = useI18n()

const TABS = [
  { id: 'inbox', icon: Inbox },
  { id: 'runs', icon: MessageSquare },
  { id: 'note', icon: FileText },
  { id: 'project', icon: Settings2 },
] as const

const visible = computed(() => TABS.filter((item) => !props.hidden?.includes(item.id)))
</script>

<template>
  <nav
    class="shrink-0 grid border-t border-border bg-card pb-[env(safe-area-inset-bottom)]"
    :style="{ gridTemplateColumns: `repeat(${visible.length}, minmax(0, 1fr))` }"
    role="tablist"
  >
    <button
      v-for="item in visible"
      :key="item.id"
      type="button"
      role="tab"
      :aria-selected="tab === item.id"
      class="relative flex flex-col items-center gap-0.5 pt-2 pb-1.5 text-2xs font-medium transition-colors cursor-pointer"
      :class="tab === item.id ? 'text-primary' : 'text-muted-foreground hover:text-foreground'"
      @click="emit('update:tab', item.id)"
    >
      <span class="relative">
        <component :is="item.icon" class="h-5 w-5" />
        <CountPill
          v-if="item.id === 'inbox' && inboxCount > 0"
          size="sm"
          tone="warning"
          class="absolute -top-1.5 -right-2.5"
        >
          {{ inboxCount > 99 ? '99+' : inboxCount }}
        </CountPill>
      </span>
      {{ t(`controller.tabs.${item.id}`) }}
    </button>
  </nav>
</template>
