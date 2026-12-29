<script setup lang="ts">
// GitHub Mentions: the issues / PRs / discussions where someone @-mentioned one
// of the user's GitHub accounts in the last 3 days (backend `github_mentions`).
// Opens on the backend's cached round; GitHub is asked only when there is none
// yet (or on Refresh). Rows open on GitHub, start "Check with AI" (a pinned
// issue / PR session with a fixed prompt) or mute their thread / repo.
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { useGithubMentionsStore } from '@/stores/githubMentions'
import { showEmpty, splitErrors, visibleMentions, type MentionRow as Row } from '@/lib/githubMentions'
import { visibleInterval } from '@/lib/visibleInterval'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { Banner, Button, EmptyState, PageHeader, Skeleton } from '@/components/ui'
import MentionRow from '@/components/githubMentions/MentionRow.vue'
import MentionsDisplayPopover from '@/components/githubMentions/MentionsDisplayPopover.vue'
import { AtSign, RefreshCw } from 'lucide-vue-next'

const { t } = useI18n()
const router = useRouter()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { openLink } = useOpenExternal()
const store = useGithubMentionsStore()

// Shared clock for the rows' relative times, so a long-open screen moves on.
const now = ref(Date.now())
let stopClock: (() => void) | null = null
onMounted(async () => {
  stopClock = visibleInterval(() => { now.value = Date.now() }, 60_000)
  await store.startSync()
  // Covers a poll period of 0 (manual only) and the first visit after switching it on.
  if (!store.fetchedAt) store.refresh()
})
onBeforeUnmount(() => stopClock?.())

const rows = computed(() => visibleMentions(store.rows))
const warnings = computed(() => splitErrors(store.errors))
const empty = computed(() => store.fetchedAt !== null && showEmpty(store.rows, store.errors, store.error))

function failToast(summaryKey: string) {
  return (e: unknown) => toastError(e, { summary: t(summaryKey) })
}

function openOnGithub(row: Row) {
  openLink(row.html_url, 'githubMentions.open')
  store.markOpened(row.key).catch(failToast('errors.githubMentions.markOpenedFailed'))
}

async function checkOrView(row: Row) {
  if (row.run_id && row.run_project_id) {
    store.markOpened(row.key).catch(failToast('errors.githubMentions.markOpenedFailed'))
    router.push(`/projects/${row.run_project_id}/run/${row.run_id}`)
    return
  }
  try {
    const answer = await store.check(row)
    if (!answer) return
    if (answer.goal) {
      // The run streams in the background: stay on this screen, the button becomes "View session".
      toast.success(t('githubMentions.checking', { repo: `${row.owner}/${row.repo}`, number: row.number ?? '' }))
    } else {
      router.push(`/projects/${answer.project_id}/run/${answer.run_id}`)
    }
  } catch (e) {
    failToast('errors.githubMentions.checkFailed')(e)
  }
}

function mute(row: Row, scope: 'thread' | 'repo') {
  const repo = `${row.owner}/${row.repo}`
  const [key, label] = scope === 'repo'
    ? [`repo:${repo}`.toLowerCase(), repo]
    : [row.thread_key, `${repo}${row.number ? `#${row.number}` : ''} · ${row.title}`]
  store.mute(scope, key, label).catch(failToast('errors.githubMentions.muteFailed'))
}

function unmute(key: string) {
  store.unmute(key).catch(failToast('errors.githubMentions.muteFailed'))
}
</script>

<template>
  <div class="flex h-full flex-col">
    <PageHeader :title="t('githubMentions.title')" :count="rows.length || null">
      <template #meta>
        <span class="truncate text-xs text-muted-foreground">{{ t('githubMentions.window') }}</span>
      </template>
      <template #actions>
        <Button variant="outline" size="icon" :disabled="store.loading" :title="t('common.refresh')" :aria-label="t('common.refresh')" @click="store.refresh()">
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': store.loading }" />
        </Button>
        <MentionsDisplayPopover :muted="store.muted" @unmute="unmute" />
      </template>
    </PageHeader>

    <div class="flex-1 overflow-auto p-6">
      <!-- Accounts whose token cannot read notifications: named, the others still show. -->
      <Banner v-for="w in warnings.scope" :key="`scope-${w.account_id}`" tone="warning" class="mb-3">
        {{ t('githubMentions.errors.missing_notifications_scope', { account: w.account_label }) }}
      </Banner>
      <Banner v-if="warnings.failed.length > 0" tone="warning" class="mb-3">
        <p class="font-medium text-warning">{{ t('githubMentions.partialFailTitle', { count: warnings.failed.length }, warnings.failed.length) }}</p>
        <p class="mt-0.5 text-muted-foreground">
          {{ warnings.failed.map(w => w.account_label).join(', ') }} — {{ t('githubMentions.partialFailBody') }}
        </p>
        <template #actions>
          <Button variant="outline" size="xs" :disabled="store.loading" @click="store.refresh()">{{ t('common.refresh') }}</Button>
        </template>
      </Banner>
      <!-- The whole round failed (timeout…): the last list stays below. -->
      <Banner v-if="store.error" tone="destructive" class="mb-3">
        <p class="font-medium">{{ t('githubMentions.loadFailedTitle') }}</p>
        <p class="mt-0.5 text-muted-foreground">{{ store.error }}</p>
        <template #actions>
          <Button variant="outline" size="xs" :disabled="store.loading" @click="store.refresh()">{{ t('common.retry') }}</Button>
        </template>
      </Banner>

      <div v-if="store.fetchedAt === null && !store.error" class="flex flex-col gap-3">
        <div v-for="(w, i) in [70, 55, 80]" :key="i" class="flex flex-col gap-2 rounded-lg border border-border/60 bg-card p-3">
          <Skeleton class="h-2.5 w-40 rounded" />
          <Skeleton class="h-3.5 rounded" :style="{ width: `${w}%` }" />
          <Skeleton class="h-2.5 w-3/4 rounded" />
        </div>
      </div>

      <EmptyState v-else-if="empty" fill :icon="AtSign" :title="t('githubMentions.empty')" />

      <div v-else class="flex flex-col gap-2">
        <MentionRow
          v-for="row in rows"
          :key="row.key"
          :row="row"
          :now="now"
          :busy="store.busy"
          @open="openOnGithub(row)"
          @check="checkOrView(row)"
          @mute="(scope) => mute(row, scope)"
        />
      </div>
    </div>
  </div>
</template>
