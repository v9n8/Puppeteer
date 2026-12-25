<script setup lang="ts">
// "Hidden PRs (n)" section of the PR inbox Display popover: the PRs hidden one
// by one from the review list, each with "Show again". Lists only the hidden
// PRs of the current round (the others have no title to show); "Show all
// again" clears every stored key, those too — so it stays reachable while any
// key is stored, even with none in this round. Not a modal: a modal would need
// its open state and mount in PrInboxView, whose size is capped.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { usePrInboxStore } from '@/stores/prInbox'
import { hiddenPrKey, hiddenPrsIn } from '@/lib/prInboxHidden'
import { Button } from '@/components/ui'
import { ChevronRight, EyeOff } from 'lucide-vue-next'

const { t } = useI18n()
const store = usePrInboxStore()
const expanded = ref(false)
const items = computed(() => hiddenPrsIn(store.items, store.hiddenPrs))
</script>

<template>
  <div class="pt-3 border-t border-border/60">
    <button
      type="button"
      class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer hover:bg-accent/60 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-default disabled:opacity-50 disabled:hover:bg-transparent"
      :disabled="store.hiddenPrs.length === 0"
      :aria-expanded="expanded"
      @click="expanded = !expanded"
    >
      <EyeOff class="h-4 w-4 shrink-0 text-muted-foreground" />
      <span class="min-w-0 flex-1 text-sm text-foreground truncate">{{ t('prInbox.hiddenPrs.title', { count: items.length }) }}</span>
      <ChevronRight
        class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform"
        :class="{ 'rotate-90': expanded && store.hiddenPrs.length > 0 }"
      />
    </button>
    <template v-if="expanded">
      <ul v-if="items.length > 0" class="mt-1 flex max-h-48 flex-col overflow-y-auto">
        <li v-for="item in items" :key="hiddenPrKey(item)" class="flex items-center gap-2 py-0.5 pl-7 pr-1">
          <span class="min-w-0 flex-1 truncate text-xs text-muted-foreground" :title="item.title">
            <span class="text-foreground">{{ item.repo }} #{{ item.number }}</span> {{ item.title }}
          </span>
          <Button
            variant="ghost"
            size="xs"
            class="shrink-0"
            :aria-label="t('prInbox.hiddenPrs.showLabel', { pr: `${item.repo} #${item.number}` })"
            @click="store.unhidePr(hiddenPrKey(item))"
          >
            {{ t('prInbox.hiddenPrs.show') }}
          </Button>
        </li>
      </ul>
      <Button variant="ghost" size="xs" class="mt-1 ml-6" @click="store.unhideAllPrs()">
        {{ t('prInbox.hiddenPrs.showAll') }}
      </Button>
    </template>
  </div>
</template>
