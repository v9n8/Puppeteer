<script setup lang="ts">
// Threads › Add › From a Telegram bot: paste a t.me message link, or pick one of the recent
// reply chains (or a whole forum topic) of a chat a bot watches. Messages come from the bot's
// buffer only (no request to Telegram here); the thread fills itself as new replies arrive.
// Chat titles and message text are someone else's data: shown with {{ }} only.
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { AppSelect, Button, Input, Spinner } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { formatDateTime } from '@/lib/dateFormat'
import { errorCode, type AddSlackThreadResult } from '@/stores/slackThreads'
import { useSlackText } from './useSlackText'
import type { BotSourceLike } from '@/lib/channelTypes'
import type { TelegramChainLike, TelegramTopicLike } from '@/lib/telegramImport'
import { parseTelegramLink } from '@/lib/telegramLink'
import { recentChains, type TelegramBotChatLike } from '@/lib/telegramBot'

const props = defineProps<{ projectId?: string | null }>()
const emit = defineEmits<{ added: [result: AddSlackThreadResult] }>()

const { t } = useI18n()
const { errorText } = useSlackText()

interface WatchedChat { botId: string; chat: TelegramBotChatLike }
interface Recent { chains: TelegramChainLike[]; topics: TelegramTopicLike[] }

const link = ref('')
const watched = ref<WatchedChat[]>([])
const chatKey = ref('')
/** '' = outside topics, else a topic id. */
const topicKey = ref('')
const recent = ref<Recent | null>(null)
const loading = ref(true)
const adding = ref(false)
const error = ref<string | null>(null)

const linkOk = computed(() => parseTelegramLink(link.value) !== null)
const current = computed(() => watched.value.find((w) => `${w.botId}:${w.chat.chatId}` === chatKey.value) ?? null)
const topicId = computed(() => (topicKey.value ? Number(topicKey.value) : null))
const chains = computed(() => (recent.value ? recentChains(recent.value.chains, topicId.value) : []))
const chatOptions = computed(() => watched.value.map((w) => ({ value: `${w.botId}:${w.chat.chatId}`, label: w.chat.title || w.chat.peer })))
const topicOptions = computed(() => [
  { value: '', label: t('slackThread.telegram.noTopic') },
  ...(recent.value?.topics ?? []).map((tp) => ({ value: String(tp.id), label: tp.name || String(tp.id) })),
])

function showError(e: unknown) {
  const { code, detail } = errorCode(e)
  error.value = errorText(code, detail)
}

onMounted(async () => {
  try {
    const bots = await invoke<BotSourceLike[]>('list_telegram_bots')
    const lists = await Promise.all(
      bots.map(async (b) => (await invoke<TelegramBotChatLike[]>('list_telegram_bot_chats', { botId: b.id })).map((chat) => ({ botId: b.id, chat }))),
    )
    watched.value = lists.flat().filter((w) => w.chat.state === 'watched')
    chatKey.value = chatOptions.value[0]?.value ?? ''
  } catch (e) {
    showError(e)
  } finally {
    loading.value = false
  }
})

watch(current, async (w) => {
  recent.value = null
  topicKey.value = ''
  if (!w) return
  const key = chatKey.value
  try {
    const answer = await invoke<Recent>('list_telegram_recent_chains', { botId: w.botId, chatId: w.chat.chatId })
    // A slower answer for a chat no longer selected must not replace the current list.
    if (chatKey.value === key) recent.value = answer
  } catch (e) {
    if (chatKey.value === key) showError(e)
  }
})

async function add(args: { link: string } | { pick: { botId: string; chatId: number; rootId: number; topicId: number | null; wholeTopic: boolean } }) {
  if (adding.value) return
  adding.value = true
  error.value = null
  try {
    emit('added', await invoke<AddSlackThreadResult>('add_telegram_bot_thread', { link: null, pick: null, ...args, projectId: props.projectId ?? null }))
  } catch (e) {
    showError(e)
  } finally {
    adding.value = false
  }
}

function addChain(rootId: number) {
  const w = current.value
  if (w) void add({ pick: { botId: w.botId, chatId: w.chat.chatId, rootId, topicId: topicId.value, wholeTopic: false } })
}

function addTopic() {
  const w = current.value
  const topic = topicId.value
  if (w && topic !== null) void add({ pick: { botId: w.botId, chatId: w.chat.chatId, rootId: topic, topicId: topic, wholeTopic: true } })
}
</script>

<template>
  <div class="space-y-3 text-xs">
    <form class="space-y-1" @submit.prevent="linkOk && add({ link: link.trim() })">
      <p class="text-muted-foreground">{{ t('slackThread.telegram.linkHint') }}</p>
      <div class="flex gap-2">
        <Input v-model="link" class="flex-1" placeholder="https://t.me/c/…" spellcheck="false" :aria-label="t('slackThread.telegram.linkHint')" />
        <Button size="sm" type="submit" :disabled="!linkOk || adding">{{ t('slackThread.add.submit') }}</Button>
      </div>
    </form>
    <p v-if="error" class="text-destructive">{{ error }}</p>

    <p v-if="loading" class="flex items-center gap-1.5 text-muted-foreground">
      <Spinner size="xs" />
      {{ t('channels.loading') }}
    </p>
    <template v-else-if="watched.length">
      <div class="space-y-1">
        <p class="font-medium">{{ t('slackThread.telegram.recentChains') }}</p>
        <AppSelect v-model="chatKey" :options="chatOptions" :aria-label="t('slackThread.telegram.pickChat')" />
      </div>
      <div v-if="recent?.topics.length" class="flex items-end gap-2">
        <AppSelect v-model="topicKey" class="flex-1" :options="topicOptions" :aria-label="t('slackThread.telegram.pickTopic')" />
        <Button v-if="topicId !== null" size="sm" variant="outline" :disabled="adding" @click="addTopic">
          {{ t('slackThread.telegram.wholeTopic') }}
        </Button>
      </div>
      <p v-if="recent && !chains.length" class="text-muted-foreground">{{ t('slackThread.telegram.noChains') }}</p>
      <ul v-else-if="chains.length" class="max-h-72 space-y-1 overflow-y-auto">
        <li v-for="c in chains" :key="c.rootId" class="flex items-center gap-2 rounded-md p-1.5 hover:bg-accent/40">
          <span class="min-w-0 flex-1">
            <span class="block truncate">{{ c.title || '…' }}</span>
            <span class="text-2xs text-muted-foreground">
              {{ t('slackThread.telegram.replies', c.replies) }} · {{ formatDateTime(new Date(c.lastDate * 1000)) }}
            </span>
          </span>
          <Button size="xs" variant="outline" :disabled="adding" @click="addChain(c.rootId)">{{ t('slackThread.add.submit') }}</Button>
        </li>
      </ul>
    </template>
  </div>
</template>
