<script setup lang="ts">
// The written-files count (`writtenFileCount`), opening the Changed files tab: a header button,
// or a menu row (`item`) when the header folds its tools into one menu.
import { useI18n } from 'vue-i18n'
import { FileDiff } from 'lucide-vue-next'
import { DropdownItem } from '@/components/ui'
import { useSessionTabsStore } from '@/stores/sessionTabs'
import { useRunSession } from '@/components/sessions/useRunSession'

const { t } = useI18n()
const { currentRunId } = useRunSession()
const tabsStore = useSessionTabsStore()

defineProps<{
  count: number
  item?: boolean
}>()

function openTab() {
  if (currentRunId.value) tabsStore.openChanged(currentRunId.value)
}
</script>

<template>
  <template v-if="count">
    <DropdownItem v-if="item" :title="t('misc.mentionedFiles.countTitle', { count })" @click="openTab">
      <FileDiff class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      {{ t('misc.mentionedFiles.button', { count }) }}
    </DropdownItem>
    <button
      v-else
      type="button"
      class="flex h-7 min-w-7 cursor-pointer items-center justify-center gap-1 rounded-md px-1.5 text-2xs font-medium leading-none text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      :title="t('misc.mentionedFiles.countTitle', { count })"
      :aria-label="t('misc.mentionedFiles.button', { count })"
      @click="openTab"
    >
      <FileDiff class="h-3.5 w-3.5" aria-hidden="true" />
      <span>{{ count }}</span>
    </button>
  </template>
</template>
