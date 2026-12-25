<script setup lang="ts">
// The PR Inbox "My PRs" tab (PrInboxView): the open PRs the user's accounts
// authored, in the groups of lib/myPrs. No search, filters or bulk actions; the
// round that refreshes the review list refreshes this one (stores/myPrs).
import { computed, onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { useMyPrsStore } from '@/stores/myPrs'
import { groupLabelKey, groupMyPrs } from '@/lib/myPrs'
import { Banner, Button, EmptyState, Skeleton } from '@/components/ui'
import MyPrRow from './MyPrRow.vue'
import { GitPullRequest, RefreshCw } from 'lucide-vue-next'

defineProps<{
  /** Shared clock of the view (epoch ms). */
  now: number
  /** Under the review list on the "All" tab: an empty list is one short line. */
  embedded?: boolean
}>()

const { t } = useI18n()
const store = useMyPrsStore()

onMounted(() => {
  void store.startSync()
})

const groups = computed(() => groupMyPrs(store.items).flatMap((g) => {
  const key = groupLabelKey(g.group)
  return key ? [{ ...g, label: t(key) }] : []
}))
</script>

<template>
  <div class="flex flex-col">
    <!-- Some accounts failed: the PRs listed may not be all of them. -->
    <Banner v-if="store.warnings.length > 0" tone="warning" class="mb-4">
      <p class="font-medium text-warning">{{ t('prInbox.mine.partialFailTitle', store.warnings.length) }}</p>
      <p class="mt-0.5 text-muted-foreground">
        {{ store.warnings.map(w => w.account_label).join(', ') }} — {{ t('prInbox.partialFailBody') }}
      </p>
      <template #actions>
        <Button
          variant="ghost"
          size="icon-xs"
          :disabled="store.loading"
          :title="t('common.refresh')"
          :aria-label="t('common.refresh')"
          @click="store.refresh()"
        >
          <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': store.loading }" />
        </Button>
      </template>
    </Banner>

    <!-- This part of the round failed (e.g. timed out): the last list stays below. -->
    <Banner v-if="store.error" tone="destructive" class="mb-4">
      {{ store.error }}
      <template #actions>
        <Button variant="outline" size="xs" :disabled="store.loading" @click="store.refresh()">{{ t('common.retry') }}</Button>
      </template>
    </Banner>

    <!-- No round yet: rows incoming, not "no PRs". -->
    <div v-if="!store.loaded" class="flex flex-col gap-3">
      <div
        v-for="(w, i) in [70, 52, 78]" :key="i"
        class="animate-fade-rise flex flex-col gap-2.5 rounded-lg border border-border/60 bg-card p-3"
        :style="{ animationDelay: `${i * 70}ms` }"
      >
        <Skeleton class="h-3.5 rounded" :style="{ width: `${w}%` }" />
        <div class="flex items-center gap-2">
          <Skeleton class="h-2.5 w-28 rounded" />
          <Skeleton class="h-2.5 w-16 rounded" />
        </div>
      </div>
    </div>

    <!-- Empty only when every account answered: with an error the banner says why. -->
    <p v-else-if="embedded && store.items.length === 0 && !store.error" class="text-xs text-muted-foreground">
      {{ t('prInbox.mine.empty') }}
    </p>
    <EmptyState
      v-else-if="store.items.length === 0 && !store.error"
      fill
      :icon="GitPullRequest"
      :title="t('prInbox.mine.empty')"
    >
      <Button :disabled="store.loading" @click="store.refresh()">
        <RefreshCw class="h-3.5 w-3.5" />
        {{ t('common.refresh') }}
      </Button>
    </EmptyState>

    <div v-else class="flex flex-col gap-5">
      <section v-for="g in groups" :key="g.group" class="flex flex-col gap-2">
        <h2 class="flex min-h-8 items-center gap-2 text-md font-semibold">
          {{ g.label }}
          <span class="flex h-4 min-w-4 items-center justify-center rounded-full bg-muted px-1.5 text-2xs font-medium text-muted-foreground">
            {{ g.items.length }}
          </span>
        </h2>
        <MyPrRow v-for="item in g.items" :key="item.key" :item="item" :now="now" />
      </section>
    </div>
  </div>
</template>
