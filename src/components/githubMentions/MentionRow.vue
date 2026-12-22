<script setup lang="ts">
// One mention on the Mentions screen: repo, kind + number, title, who mentioned
// the account and the excerpt (GitHub text, rendered as plain text only), when,
// the tagged account, "Open on GitHub", the AI button and the mute menu. It only
// renders; the rules live in lib/githubMentions and the store does the work.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { updatedAgo } from '@/lib/prInboxPoll'
import { rowAction, type MentionRow } from '@/lib/githubMentions'
import { Badge, Button, DropdownItem, DropdownMenu } from '@/components/ui'
import { Bot, ExternalLink, EyeOff, MoreHorizontal, PlayCircle } from 'lucide-vue-next'

const props = defineProps<{
  row: MentionRow
  /** Shared clock of the view (epoch ms), for the relative time. */
  now: number
  busy: ReadonlySet<string>
}>()

const emit = defineEmits<{
  open: []
  check: []
  mute: [scope: 'thread' | 'repo']
}>()

const { t } = useI18n()

const repoName = computed(() => `${props.row.owner}/${props.row.repo}`)
const kindLabel = computed(() => t(`githubMentions.kind.${props.row.kind}`, { number: props.row.number ?? '' }))
const action = computed(() => rowAction(props.row, props.busy))
const when = computed(() => {
  const ago = updatedAgo(props.row.mentioned_at, props.now)
  return t(ago.key, ago.params)
})
// Why the AI button is off; shown as text so it is read and reachable without a hover.
const hint = computed(() =>
  action.value === 'unmapped' ? t('githubMentions.unmapped')
    : action.value === 'discussion' ? t('githubMentions.discussionNoAi')
      : null,
)
</script>

<template>
  <div class="group flex flex-col gap-1.5 rounded-lg border border-border/60 bg-card px-3 py-2.5" :class="{ 'border-primary/40': !row.opened }">
    <div class="flex min-w-0 items-center gap-1.5 text-2xs text-muted-foreground">
      <span class="min-w-0 truncate font-mono" :title="repoName">{{ repoName }}</span>
      <Badge tone="neutral" size="xs" class="shrink-0">{{ kindLabel }}</Badge>
      <span class="shrink-0 text-muted-foreground/70">{{ when }}</span>
      <span class="ml-auto min-w-0 truncate" :title="row.account_label">{{ t('githubMentions.taggedAs', { account: row.account_label }) }}</span>
    </div>

    <div class="flex min-w-0 items-center gap-1.5">
      <span v-if="!row.opened" class="h-1.5 w-1.5 shrink-0 rounded-full bg-primary" aria-hidden="true" />
      <span class="min-w-0 truncate text-sm font-semibold leading-tight" :title="row.title">{{ row.title }}</span>
    </div>

    <p v-if="row.mentioner" class="text-xs text-muted-foreground">
      {{ t('githubMentions.mentionedBy', { who: '@' + row.mentioner }) }}
    </p>
    <p v-if="row.excerpt" class="line-clamp-3 whitespace-pre-line break-words text-xs text-foreground/90">{{ row.excerpt }}</p>

    <div class="flex min-w-0 flex-wrap items-center gap-1.5 pt-0.5">
      <Button variant="outline" size="xs" @click="emit('open')">
        <ExternalLink class="h-3 w-3" />
        {{ t('githubMentions.openOnGithub') }}
      </Button>
      <Button
        :variant="action === 'view' ? 'outline' : 'primary'"
        size="xs"
        :disabled="action === 'busy' || action === 'unmapped' || action === 'discussion'"
        :aria-describedby="hint ? `mention-hint-${row.key}` : undefined"
        @click="emit('check')"
      >
        <PlayCircle v-if="action === 'view'" class="h-3 w-3" />
        <Bot v-else class="h-3 w-3" :class="{ 'animate-pulse': action === 'busy' }" />
        {{ action === 'view' ? t('githubMentions.viewSession') : t('githubMentions.checkAi') }}
      </Button>
      <span v-if="hint" :id="`mention-hint-${row.key}`" tabindex="0" class="min-w-0 text-2xs text-muted-foreground">{{ hint }}</span>

      <DropdownMenu class="ml-auto shrink-0">
        <template #trigger>
          <Button
            variant="ghost"
            size="icon-sm"
            aria-haspopup="menu"
            :title="t('githubMentions.rowMenu')"
            :aria-label="t('githubMentions.rowMenu')"
          >
            <MoreHorizontal class="h-3.5 w-3.5" />
          </Button>
        </template>
        <DropdownItem @click="emit('mute', 'thread')">
          <EyeOff class="h-3.5 w-3.5" />
          {{ t('githubMentions.muteThread') }}
        </DropdownItem>
        <DropdownItem @click="emit('mute', 'repo')">
          <EyeOff class="h-3.5 w-3.5" />
          {{ t('githubMentions.muteRepo') }}
        </DropdownItem>
      </DropdownMenu>
    </div>
  </div>
</template>
