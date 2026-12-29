<script setup lang="ts">
// One of the user's own PRs in the "My PRs" tab (MyPrList): title (opens on
// GitHub, like the review card), `owner/repo#number`, draft / conflict badges,
// CI dot, open threads, reviewers with their state, and the last update. It
// only renders; the rules live in lib/myPrs and the backend's classify.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useOpenExternal } from '@/composables/useOpenExternal'
import type { MyPrItem } from '@/stores/myPrs'
import { myPrCiDot, openThreadsShown, reviewStateLabelKey, reviewStateTone } from '@/lib/myPrs'
import type { CiTone } from '@/lib/prInboxStats'
import { updatedAgo } from '@/lib/prInboxPoll'
import { Badge } from '@/components/ui'
import PrAvatar from './PrAvatar.vue'
import { ExternalLink, MessageSquare, Users } from 'lucide-vue-next'

const props = defineProps<{
  item: MyPrItem
  /** Shared clock of the view (epoch ms), for "Updated …". */
  now: number
}>()

const { t } = useI18n()
const { openLink } = useOpenExternal()

// Same dot as PrInboxCard.
const CI_DOT: Record<CiTone, string> = { success: 'bg-success', danger: 'bg-destructive', pending: 'bg-warning' }
const ciDot = computed(() => {
  const dot = myPrCiDot(props.item.ci_state)
  return dot ? { cls: CI_DOT[dot.tone], label: t(dot.labelKey) } : null
})

// A state this build does not know is left out rather than shown blank.
const reviewers = computed(() => props.item.reviewers.flatMap((r) => {
  const label = reviewStateLabelKey(r.state)
  const tone = reviewStateTone(r.state)
  return label && tone ? [{ ...r, label: t(label), tone }] : []
}))

const fullRef = computed(() => `${props.item.owner}/${props.item.repo}#${props.item.number}`)

const updated = computed(() => {
  if (!props.item.updated_at) return null
  const ago = updatedAgo(props.item.updated_at, props.now)
  return t('prInbox.updatedAgo', { time: t(ago.key, ago.params) })
})

function openPr() {
  openLink(props.item.html_url, 'prInbox.openMyPr')
}
</script>

<template>
  <div class="group flex flex-col gap-1.5 rounded-lg border border-border/60 bg-card px-3 py-2.5">
    <div class="flex min-w-0 items-center gap-1.5">
      <button
        type="button"
        class="min-w-0 truncate text-left text-sm font-semibold leading-tight cursor-pointer hover:text-primary transition-colors"
        :title="item.title"
        @click="openPr"
      >
        {{ item.title }}
      </button>
      <ExternalLink class="h-3 w-3 shrink-0 text-muted-foreground/50 opacity-0 group-hover:opacity-100 transition-opacity" />
      <Badge v-if="item.draft" tone="neutral" size="xs" class="shrink-0">{{ t('prInbox.draft') }}</Badge>
      <Badge v-if="item.conflict" tone="warning" size="xs" class="shrink-0">{{ t('prInbox.mine.conflict') }}</Badge>
    </div>

    <div class="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-2xs text-muted-foreground">
      <span class="min-w-0 truncate font-mono" :title="fullRef">{{ fullRef }}</span>
      <span
        v-if="ciDot"
        role="img"
        class="h-2 w-2 shrink-0 rounded-full"
        :class="ciDot.cls"
        :title="ciDot.label"
        :aria-label="ciDot.label"
      />
      <span v-if="openThreadsShown(item.open_threads)" class="flex shrink-0 items-center gap-1 text-warning">
        <MessageSquare class="h-3 w-3" aria-hidden="true" />
        {{ t('prInbox.mine.threads', { count: item.open_threads }, item.open_threads) }}
      </span>
      <span v-if="updated" class="shrink-0 text-muted-foreground">{{ updated }}</span>
    </div>

    <div v-if="reviewers.length > 0" class="flex min-w-0 flex-wrap items-center gap-1.5">
      <span
        v-for="r in reviewers"
        :key="`${r.kind}:${r.login}`"
        class="inline-flex min-w-0 items-center gap-1 text-2xs text-muted-foreground"
      >
        <PrAvatar v-if="r.kind === 'user'" :url="r.avatar_url" :name="r.login" :size="16" />
        <span v-else class="flex h-4 w-4 shrink-0 items-center justify-center rounded-full bg-muted">
          <Users class="h-2.5 w-2.5" aria-hidden="true" />
        </span>
        <span class="max-w-32 truncate" :title="r.login">{{ r.login }}</span>
        <Badge :tone="r.tone" size="xs" class="shrink-0">{{ r.label }}</Badge>
      </span>
    </div>
  </div>
</template>
